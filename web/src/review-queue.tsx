import { Button, Card, Chip, Label, Meter, Sheet, Table, Tabs, TextArea, toast } from '@heroui/react'
import { useState } from 'react'
import { ApiError, type QueueItem, api } from './api'

type Filter = 'all' | QueueItem['why']

const FILTERS: { id: Filter; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: 'low_confidence', label: 'AI unsure' },
  { id: 'farmer_reported', label: 'Reported by farmer' },
]

function confidenceColor(c: number) {
  return c >= 0.85 ? 'success' : c >= 0.7 ? 'warning' : 'danger'
}

function failed(e: unknown) {
  toast.danger('Could not save the review', {
    description: e instanceof ApiError ? e.message : 'Check your connection and try again.',
  })
}

/**
 * Decisions waiting for an agronomist (FR-15): watering advice the AI was unsure of, and advice
 * a farmer said was wrong. Approve keeps it; Change replaces it in the farmer's feed.
 */
export function ReviewQueue({ items, onReviewed }: { items: QueueItem[]; onReviewed: (item: QueueItem) => void }) {
  const [editing, setEditing] = useState<QueueItem | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const approve = async (item: QueueItem) => {
    setBusy(item.decision_id)
    try {
      await api.approve(item)
      onReviewed(item)
      toast.success(`Approved for ${item.farm_name || 'the farm'}`, { description: item.title })
    } catch (e) {
      failed(e)
    } finally {
      setBusy(null)
    }
  }

  const change = async (item: QueueItem, advice: string, note: string) => {
    try {
      await api.change(item, advice, note)
      setEditing(null)
      onReviewed(item)
      toast.success(`Changed advice sent to ${item.farm_name || 'the farmer'}`, { description: advice })
    } catch (e) {
      failed(e)
    }
  }

  return (
    <Card>
      <Card.Header>
        <Card.Title>Review queue</Card.Title>
        <Card.Description>Advice the AI was unsure of, and advice farmers reported as wrong.</Card.Description>
      </Card.Header>
      <Card.Content>
        <Tabs variant="secondary" align="start">
          <Tabs.ListContainer>
            <Tabs.List aria-label="Filter by why it is here">
              {FILTERS.map((f) => (
                <Tabs.Tab key={f.id} id={f.id} className="whitespace-nowrap">
                  {f.label} ({items.filter((i) => f.id === 'all' || i.why === f.id).length})
                  <Tabs.Indicator />
                </Tabs.Tab>
              ))}
            </Tabs.List>
          </Tabs.ListContainer>
          {FILTERS.map((f) => (
            <Tabs.Panel key={f.id} id={f.id} className="pt-3">
              <QueueTable
                items={items.filter((i) => f.id === 'all' || i.why === f.id)}
                busy={busy}
                onApprove={(i) => void approve(i)}
                onChange={setEditing}
              />
            </Tabs.Panel>
          ))}
        </Tabs>
      </Card.Content>

      <ChangeAdviceSheet item={editing} onClose={() => setEditing(null)} onSave={change} />
    </Card>
  )
}

function QueueTable({
  items,
  busy,
  onApprove,
  onChange,
}: {
  items: QueueItem[]
  busy: string | null
  onApprove: (item: QueueItem) => void
  onChange: (item: QueueItem) => void
}) {
  return (
    <Table>
      <Table.ScrollContainer>
        <Table.Content aria-label="Advice waiting for review" className="min-w-[760px]">
          <Table.Header>
            <Table.Column isRowHeader>Farm</Table.Column>
            <Table.Column>Advice</Table.Column>
            <Table.Column>Confidence</Table.Column>
            <Table.Column>Why it is here</Table.Column>
            <Table.Column className="text-end">Actions</Table.Column>
          </Table.Header>
          <Table.Body renderEmptyState={() => <p className="py-6 text-center text-muted">Nothing waiting.</p>}>
            {items.map((q) => (
              <Table.Row key={q.decision_id} id={q.decision_id}>
                <Table.Cell>
                  <p className="font-semibold">{q.farm_name || 'Unnamed farm'}</p>
                  <p className="text-xs text-muted">{[q.field_name, q.crop].filter(Boolean).join(' · ')}</p>
                </Table.Cell>
                <Table.Cell>
                  <p>{q.title}</p>
                  <p className="text-xs text-muted">{q.reason}</p>
                </Table.Cell>
                <Table.Cell>
                  <Meter
                    aria-label="Confidence"
                    className="w-32"
                    size="sm"
                    value={Math.round(q.confidence * 100)}
                    color={confidenceColor(q.confidence)}
                  >
                    <Meter.Output className="text-xs" />
                    <Meter.Track>
                      <Meter.Fill />
                    </Meter.Track>
                  </Meter>
                </Table.Cell>
                <Table.Cell className="text-sm text-muted">
                  {q.why === 'farmer_reported' ? (
                    <div className="flex flex-col items-start gap-1">
                      <Chip size="sm" color="warning" variant="soft">
                        Reported by farmer
                      </Chip>
                      {q.note && <span>“{q.note}”</span>}
                    </div>
                  ) : (
                    'AI was unsure'
                  )}
                </Table.Cell>
                <Table.Cell>
                  <div className="flex justify-end gap-2">
                    <Button size="sm" variant="ghost" onPress={() => onChange(q)} isDisabled={busy !== null}>
                      Change
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      onPress={() => onApprove(q)}
                      isPending={busy === q.decision_id}
                      isDisabled={busy !== null}
                    >
                      Approve
                    </Button>
                  </div>
                </Table.Cell>
              </Table.Row>
            ))}
          </Table.Body>
        </Table.Content>
      </Table.ScrollContainer>
    </Table>
  )
}

/** Side sheet to rewrite a piece of advice before it goes back to the farmer. */
function ChangeAdviceSheet({
  item,
  onClose,
  onSave,
}: {
  item: QueueItem | null
  onClose: () => void
  onSave: (item: QueueItem, advice: string, note: string) => Promise<void>
}) {
  return (
    <Sheet isOpen={item !== null} onOpenChange={(open) => !open && onClose()} placement="right">
      <Sheet.Backdrop>
        <Sheet.Content className="w-full max-w-md">
          <Sheet.Dialog>
            {/* Keyed by item so the form resets for each piece of advice. */}
            {item && <ChangeAdviceForm key={item.decision_id} item={item} onSave={onSave} />}
          </Sheet.Dialog>
        </Sheet.Content>
      </Sheet.Backdrop>
    </Sheet>
  )
}

function ChangeAdviceForm({
  item,
  onSave,
}: {
  item: QueueItem
  onSave: (item: QueueItem, advice: string, note: string) => Promise<void>
}) {
  const [advice, setAdvice] = useState(item.title)
  const [note, setNote] = useState('')
  const [saving, setSaving] = useState(false)

  const save = async () => {
    setSaving(true)
    await onSave(item, advice.trim(), note.trim())
    setSaving(false)
  }

  return (
    <>
      <Sheet.CloseTrigger />
      <Sheet.Header>
        <Sheet.Heading>Change advice</Sheet.Heading>
        <p className="text-sm text-muted">{[item.farm_name, item.field_name, item.crop].filter(Boolean).join(' · ')}</p>
      </Sheet.Header>
      <Sheet.Body className="flex flex-col gap-5">
        <div className="flex flex-col gap-2">
          <Label htmlFor="advice-text">What the farmer will see</Label>
          <TextArea id="advice-text" rows={3} maxLength={300} value={advice} onChange={(e) => setAdvice(e.target.value)} />
          <p className="text-xs text-muted">AI said: {item.reason}</p>
          {item.note && <p className="text-xs text-muted">Farmer said: “{item.note}”</p>}
        </div>
        <div className="flex flex-col gap-2">
          <Label htmlFor="advice-note">Why (shown under the advice)</Label>
          <TextArea
            id="advice-note"
            rows={3}
            maxLength={500}
            placeholder="Your agronomist changed this advice."
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
        </div>
      </Sheet.Body>
      <Sheet.Footer className="flex justify-end gap-2">
        <Sheet.Close>
          <Button variant="secondary">Cancel</Button>
        </Sheet.Close>
        <Button isPending={saving} isDisabled={advice.trim() === ''} onPress={() => void save()}>
          Send to farmer
        </Button>
      </Sheet.Footer>
    </>
  )
}
