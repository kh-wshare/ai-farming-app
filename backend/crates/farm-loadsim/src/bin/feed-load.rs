//! feed-load: calls `GET /v1/feed` for many farmers at once and reports the response times
//! (NFR-03: p95 < 300 ms). `scripts/loadtest.sh` runs it after the readings, when the simulated
//! farmers' feeds have items.
//!
//! The farmers are the simulated fields' owners: `scripts/seed.sh` makes each field its own farmer
//! (`farmer_id = field_id`), read from `SIM_DEVICES_FILE`. Access tokens are signed with the
//! API's key (`FEED_JWT_SECRET_FILE`), the way farm-api signs them, so no sign-in is needed.
//!
//! * `FEED_API_URL` (default `http://127.0.0.1:8080`)
//! * `FEED_REQUESTS` in all (default 2000), `FEED_CONCURRENCY` at a time (default 20)
//!
//! Ends with `feed requests=… errors=… p50_ms=… p95_ms=… p99_ms=…`.

use std::{
    collections::BTreeSet,
    env,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::Serialize;
use uuid::Uuid;

fn var<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// farm-api's access token claims (`auth/token.rs`).
#[derive(Serialize)]
struct Claims {
    sub: Uuid,
    role: &'static str,
    iss: &'static str,
    iat: i64,
    exp: i64,
}

/// The distinct field ids in the devices file (`farm_id,field_id,device_id,kind`).
fn farmers(csv: &str) -> Result<Vec<Uuid>> {
    let text = std::fs::read_to_string(csv).with_context(|| format!("cannot read {csv}"))?;
    let ids: BTreeSet<Uuid> = text
        .lines()
        .filter_map(|l| l.split(',').nth(1))
        .map(|id| id.trim().parse().context("bad field id"))
        .collect::<Result<_>>()?;
    Ok(ids.into_iter().collect())
}

/// The `q` quantile of sorted `ms`.
fn quantile(ms: &[f64], q: f64) -> f64 {
    if ms.is_empty() {
        return 0.0;
    }
    let rank = (q * ms.len() as f64).ceil() as usize;
    ms[rank.clamp(1, ms.len()) - 1]
}

#[tokio::main]
async fn main() -> Result<()> {
    let url = env::var("FEED_API_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into());
    let csv = env::var("SIM_DEVICES_FILE").unwrap_or_else(|_| "sim-devices.csv".into());
    let secret_file =
        env::var("FEED_JWT_SECRET_FILE").context("FEED_JWT_SECRET_FILE is not set")?;
    let requests: usize = var("FEED_REQUESTS", 2000);
    let concurrency: usize = var("FEED_CONCURRENCY", 20).max(1);

    let secret =
        std::fs::read(&secret_file).with_context(|| format!("cannot read {secret_file}"))?;
    let key = EncodingKey::from_secret(secret.trim_ascii());
    let now = Utc::now().timestamp();
    let tokens: Vec<String> = farmers(&csv)?
        .into_iter()
        .map(|sub| {
            let claims = Claims {
                sub,
                role: "farmer",
                iss: "farm-api",
                iat: now,
                exp: now + 15 * 60,
            };
            jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &key)
        })
        .collect::<Result<_, _>>()?;
    if tokens.is_empty() {
        bail!("no farmers in {csv}");
    }
    println!(
        "feed-load: {requests} requests, {concurrency} at a time, {} farmers",
        tokens.len()
    );

    let client = reqwest::Client::new();
    let tokens = Arc::new(tokens);
    let next = Arc::new(AtomicUsize::new(0));
    let workers = (0..concurrency).map(|_| {
        let (client, tokens, next, url) =
            (client.clone(), tokens.clone(), next.clone(), url.clone());
        tokio::spawn(async move {
            let (mut ms, mut errors) = (Vec::new(), 0_usize);
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= requests {
                    break;
                }
                let started = Instant::now();
                let res = client
                    .get(format!("{url}/v1/feed?limit=20"))
                    .bearer_auth(&tokens[i % tokens.len()])
                    .send()
                    .await;
                match res {
                    Ok(r) if r.status().is_success() => {
                        // Time to the whole body, as the app sees it.
                        if r.bytes().await.is_err() {
                            errors += 1;
                            continue;
                        }
                        ms.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                    _ => errors += 1,
                }
            }
            (ms, errors)
        })
    });
    let (mut ms, mut errors) = (Vec::with_capacity(requests), 0);
    for w in workers.collect::<Vec<_>>() {
        let (m, e) = w.await?;
        ms.extend(m);
        errors += e;
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "feed requests={requests} errors={errors} p50_ms={:.1} p95_ms={:.1} p99_ms={:.1}",
        quantile(&ms, 0.5),
        quantile(&ms, 0.95),
        quantile(&ms, 0.99)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::quantile;

    #[test]
    fn quantile_is_the_nearest_rank() {
        let ms: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(quantile(&ms, 0.95), 95.0);
        assert_eq!(quantile(&ms, 0.5), 50.0);
        assert_eq!(quantile(&[7.0], 0.99), 7.0);
        assert_eq!(quantile(&[], 0.95), 0.0);
    }
}
