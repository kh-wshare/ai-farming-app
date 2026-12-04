//! Response time of every route, for NFR-03 (p95 < 300 ms): the histogram
//! `http_request_duration_seconds{route, method, status}`. Prometheus renders it with quantiles,
//! so dashboards and `scripts/loadtest.sh` read p95 from `quantile="0.95"`.

use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};

/// Added with `route_layer`, so the route's template (`/v1/decisions/{decision_id}`) is known
/// and ids don't make a metric each. On the signed-in routes it wraps the auth check too.
pub async fn track(req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unmatched".to_owned(), |p| p.as_str().to_owned());
    let method = req.method().as_str().to_owned();
    let started = Instant::now();
    let res = next.run(req).await;
    metrics::histogram!(
        "http_request_duration_seconds",
        "route" => route,
        "method" => method,
        "status" => res.status().as_u16().to_string(),
    )
    .record(started.elapsed().as_secs_f64());
    res
}
