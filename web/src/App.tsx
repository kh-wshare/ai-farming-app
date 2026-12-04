import { Alert, Avatar, Button, Card, Chip, Toast, useTheme } from '@heroui/react'
import { useEffect, useState } from 'react'
import { api } from './api'
import { ReviewQueue } from './review-queue'
import { outbreaks, summary } from './sample-data'

export default function App() {
  const [apiUp, setApiUp] = useState<boolean | null>(null)
  // The app's one theme controller: follows the OS until the user picks, then remembers.
  const { resolvedTheme, setTheme } = useTheme('system')
  const dark = resolvedTheme === 'dark'

  useEffect(() => {
    api.health().then(setApiUp).catch(() => setApiUp(false))
  }, [])

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5 p-4 sm:p-6">
      <Toast.Provider placement="bottom end" />

      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">Overview</h1>
          <p className="text-sm text-muted">Farms you advise</p>
        </div>
        <div className="flex items-center gap-3">
          <Chip color={apiUp ? 'success' : apiUp === false ? 'danger' : 'default'} variant="soft">
            {apiUp ? 'API connected' : apiUp === false ? 'API offline' : 'Checking API…'}
          </Chip>
          <Button variant="ghost" onPress={() => setTheme(dark ? 'light' : 'dark')}>
            {dark ? 'Light mode' : 'Dark mode'}
          </Button>
          <Avatar color="accent" variant="soft" aria-label="Signed in as agronomist">
            <Avatar.Fallback>AG</Avatar.Fallback>
          </Avatar>
        </div>
      </header>

      <Alert status="warning">
        <Alert.Indicator />
        <Alert.Content>
          <Alert.Title>2 active outbreaks</Alert.Title>
          <Alert.Description>{outbreaks}</Alert.Description>
        </Alert.Content>
      </Alert>

      <section aria-label="Summary" className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-3">
        {summary.map((s) => (
          <Card key={s.label}>
            <Card.Header>
              <Card.Description>{s.label}</Card.Description>
              <Card.Title className={`text-3xl font-bold ${s.tone ?? ''}`}>{s.value}</Card.Title>
            </Card.Header>
            <Card.Content className="text-xs text-muted">{s.note}</Card.Content>
          </Card>
        ))}
      </section>

      <ReviewQueue />
    </div>
  )
}
