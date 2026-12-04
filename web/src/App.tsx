import { Alert, Avatar, Button, Card, Chip, Skeleton, Toast, useTheme } from '@heroui/react'
import { useCallback, useEffect, useState } from 'react'
import { type AdvisedFarm, ApiError, type QueueItem, type User, api, resume, signOut } from './api'
import { OutbreakMap } from './outbreak-map'
import { ReviewQueue } from './review-queue'
import { SignIn } from './sign-in'

function initials(name: string) {
  return (
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0]?.toUpperCase())
      .join('') || 'AG'
  )
}

export default function App() {
  // undefined: checking the stored session; null: signed out.
  const [user, setUser] = useState<User | null | undefined>(undefined)
  // The app's one theme controller: follows the OS until the user picks, then remembers.
  const { resolvedTheme, setTheme } = useTheme('system')
  const dark = resolvedTheme === 'dark'

  useEffect(() => {
    resume()
      .then((u) => setUser(u && u.role === 'agronomist' ? u : null))
      .catch(() => setUser(null))
  }, [])

  const leave = useCallback(() => {
    signOut()
    setUser(null)
  }, [])

  const themeButton = (
    <Button variant="ghost" onPress={() => setTheme(dark ? 'light' : 'dark')}>
      {dark ? 'Light mode' : 'Dark mode'}
    </Button>
  )

  return (
    <>
      <Toast.Provider placement="bottom end" />
      {user === undefined ? null : user === null ? (
        <SignIn onSignedIn={setUser} />
      ) : (
        <Dashboard
          user={user}
          themeButton={themeButton}
          onSignOut={leave}
        />
      )}
    </>
  )
}

function Dashboard({ user, themeButton, onSignOut }: { user: User; themeButton: React.ReactNode; onSignOut: () => void }) {
  const [farms, setFarms] = useState<AdvisedFarm[] | null>(null)
  const [queue, setQueue] = useState<QueueItem[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  // Bumped by "Try again" to load once more.
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    let live = true
    Promise.all([api.advisedFarms(), api.reviewQueue()])
      .then(([f, q]) => {
        if (!live) return
        setFarms(f.items)
        setQueue(q.items)
        setError(null)
      })
      .catch((e: unknown) => {
        if (!live) return
        if (e instanceof ApiError && e.status === 401) return onSignOut()
        setError(e instanceof ApiError ? e.message : 'Could not reach the server.')
      })
    return () => {
      live = false
    }
  }, [attempt, onSignOut])

  const fields = farms?.reduce((n, f) => n + f.fields.length, 0) ?? 0
  const reported = queue?.filter((q) => q.why === 'farmer_reported').length ?? 0

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5 p-4 sm:p-6">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">Overview</h1>
          <p className="text-sm text-muted">Farms you advise</p>
        </div>
        <div className="flex items-center gap-3">
          {themeButton}
          <Button variant="ghost" onPress={onSignOut}>
            Sign out
          </Button>
          <Avatar color="accent" variant="soft" aria-label={`Signed in as ${user.name || user.phone}`}>
            <Avatar.Fallback>{initials(user.name)}</Avatar.Fallback>
          </Avatar>
        </div>
      </header>

      {error && (
        <Alert status="danger">
          <Alert.Indicator />
          <Alert.Content>
            <Alert.Title>Could not load the dashboard</Alert.Title>
            <Alert.Description>{error}</Alert.Description>
          </Alert.Content>
          <Button
            size="sm"
            variant="secondary"
            onPress={() => {
              setError(null)
              setAttempt((n) => n + 1)
            }}
          >
            Try again
          </Button>
        </Alert>
      )}

      <section aria-label="Summary" className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3">
        <Stat label="Farms advised" value={farms?.length} note={`${fields} fields`} />
        <Stat
          label="Waiting for your review"
          value={queue?.length}
          note={reported ? `${reported} reported by farmers` : 'AI advice under 70% confidence'}
          tone={queue?.length ? 'text-danger' : undefined}
        />
      </section>

      {farms?.length === 0 && (
        <Alert>
          <Alert.Indicator />
          <Alert.Content>
            <Alert.Title>No farms yet</Alert.Title>
            <Alert.Description>An admin assigns the farms you advise. Their advice appears here.</Alert.Description>
          </Alert.Content>
        </Alert>
      )}

      {queue ? (
        <ReviewQueue
          items={queue}
          onReviewed={(item) => setQueue((q) => q?.filter((i) => i.decision_id !== item.decision_id) ?? null)}
        />
      ) : (
        !error && <Skeleton className="h-64 rounded-3xl" />
      )}
      {farms && farms.length > 0 && <OutbreakMap farms={farms} />}
      <p className="text-xs text-muted">
        Signed in as {user.name || user.phone}.{' '}
        <Chip size="sm" variant="soft">
          agronomist
        </Chip>
      </p>
    </div>
  )
}

function Stat({ label, value, note, tone }: { label: string; value?: number; note: string; tone?: string }) {
  return (
    <Card>
      <Card.Header>
        <Card.Description>{label}</Card.Description>
        {value === undefined ? (
          <Skeleton className="h-9 w-16 rounded-lg" />
        ) : (
          <Card.Title className={`text-3xl font-bold ${tone ?? ''}`}>{value}</Card.Title>
        )}
      </Card.Header>
      <Card.Content className="text-xs text-muted">{note}</Card.Content>
    </Card>
  )
}
