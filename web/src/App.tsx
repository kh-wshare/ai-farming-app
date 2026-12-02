import { Button, Card, Chip, Meter, Label } from '@heroui/react'
import { useEffect, useState } from 'react'
import { api } from './api'

// Sample data until the review-queue endpoint exists (FR-15). Shapes match the design canvas.
const summary = [
  { label: 'Farms advised', value: '42', note: '118 fields · 96 with sensors' },
  { label: 'Waiting for your review', value: '7', note: 'Low-confidence AI advice', tone: 'text-danger' },
  { label: 'Advice accepted (7 days)', value: '81%', note: 'Up from 74% last week' },
  { label: 'Active outbreaks', value: '2', note: 'Rice blast, brown planthopper', tone: 'text-warning' },
]

const queue = [
  { farm: 'Farm 12', field: 'River plot · rice', advice: 'Rice blast — remove leaves', confidence: 81, why: 'Farmer asked for review' },
  { farm: 'Farm 7', field: 'East block · maize', advice: 'Water 2,400 L', confidence: 64, why: 'Sensors disagree by 12 pts' },
  { farm: 'Farm 31', field: 'Garden · chili', advice: 'Fertilizer: NPK 15-15-15', confidence: 58, why: 'No soil test on file' },
  { farm: 'Farm 4', field: 'North paddy · rice', advice: 'Wait — rain likely', confidence: 72, why: 'Forecast models disagree' },
]

function confidenceColor(c: number) {
  return c >= 85 ? 'success' : c >= 70 ? 'warning' : 'danger'
}

export default function App() {
  const [apiUp, setApiUp] = useState<boolean | null>(null)

  useEffect(() => {
    api.health().then(setApiUp).catch(() => setApiUp(false))
  }, [])

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5 p-6">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">Overview</h1>
          <p className="text-sm text-muted">Farms you advise</p>
        </div>
        <Chip color={apiUp ? 'success' : apiUp === false ? 'danger' : 'default'} variant="soft">
          {apiUp ? 'API connected' : apiUp === false ? 'API offline' : 'Checking API…'}
        </Chip>
      </header>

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

      <Card>
        <Card.Header>
          <Card.Title>Review queue</Card.Title>
          <Card.Description>AI advice below the confidence threshold, waiting for an agronomist.</Card.Description>
        </Card.Header>
        <Card.Content className="flex flex-col divide-y divide-separator">
          {queue.map((q) => (
            <div key={q.farm} className="flex flex-wrap items-center gap-4 py-3">
              <div className="min-w-40 flex-1">
                <p className="font-semibold">{q.farm}</p>
                <p className="text-xs text-muted">{q.field}</p>
              </div>
              <p className="min-w-48 flex-1">{q.advice}</p>
              <Meter className="w-40" value={q.confidence} color={confidenceColor(q.confidence)}>
                <Label className="text-xs">Confidence</Label>
                <Meter.Output className="text-xs" />
                <Meter.Track>
                  <Meter.Fill />
                </Meter.Track>
              </Meter>
              <p className="min-w-40 flex-1 text-sm text-muted">{q.why}</p>
              <div className="flex gap-2">
                <Button size="sm" variant="secondary">Change</Button>
                <Button size="sm" variant="primary">Approve</Button>
              </div>
            </div>
          ))}
        </Card.Content>
      </Card>
    </div>
  )
}
