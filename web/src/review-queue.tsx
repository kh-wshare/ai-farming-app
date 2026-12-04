import { Button, Card, Chip, Description, Label, Meter, Sheet, Switch, Table, Tabs, TextArea, toast } from '@heroui/react'
import { useState } from 'react'
import { type AdviceKind, type QueueItem, queue as sampleQueue } from './sample-data'

const FILTERS: { id: 'all' | AdviceKind; label: string }[] = [
  { id: 'all', label: 'All' },
  { id: 'disease', label: 'Disease' },
  { id: 'water', label: 'Water' },
  { id: 'fertilizer', label: 'Fertilizer' },
]

function confidenceColor(c: number) {
  return c >= 85 ? 'success' : c >= 70 ? 'warning' : 'danger'
}

/** AI advice below the confidence threshold, for an agronomist to approve or change (FR-15). */
export function ReviewQueue() {
  const [items, setItems] = useState<QueueItem[]>(sampleQueue)
  const [editing, setEditing] = useState<QueueItem | null>(null)

  const approve = (item: QueueItem) => {
    setItems((all) => all.filter((i) => i.id !== item.id))
    toast.success(`Approved for ${item.farm}`, { description: item.advice })
  }

  const saveChange = (item: QueueItem, advice: string, sms: boolean) => {
    setItems((all) => all.filter((i) => i.id !== item.id))
    setEditing(null)
    toast.success(`Changed advice sent to ${item.farm}`, {
      description: sms ? `${advice} · by push and SMS` : advice,
    })
  }

  return (
    <Card>
      <Card.Header className="flex-row flex-wrap items-start justify-between gap-2">
        <div>
          <Card.Title>Review queue</Card.Title>
          <Card.Description>AI advice below the confidence threshold, waiting for an agronomist.</Card.Description>
        </div>
        <Chip size="sm" variant="soft">
          Sample data
        </Chip>
      </Card.Header>
      <Card.Content>
        <Tabs variant="secondary" align="start">
          <Tabs.ListContainer>
            <Tabs.List aria-label="Filter by advice type">
              {FILTERS.map((f) => (
                <Tabs.Tab key={f.id} id={f.id} className="whitespace-nowrap">
                  {f.label} ({items.filter((i) => f.id === 'all' || i.kind === f.id).length})
                  <Tabs.Indicator />
                </Tabs.Tab>
              ))}
            </Tabs.List>
          </Tabs.ListContainer>
          {FILTERS.map((f) => (
            <Tabs.Panel key={f.id} id={f.id} className="pt-3">
              <QueueTable
                items={items.filter((i) => f.id === 'all' || i.kind === f.id)}
                onApprove={approve}
                onChange={setEditing}
              />
            </Tabs.Panel>
          ))}
        </Tabs>
      </Card.Content>

      <ChangeAdviceSheet item={editing} onClose={() => setEditing(null)} onSave={saveChange} />
    </Card>
  )
}

function QueueTable({
  items,
  onApprove,
  onChange,
}: {
  items: QueueItem[]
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
              <Table.Row key={q.id} id={q.id}>
                <Table.Cell>
                  <p className="font-semibold">{q.farm}</p>
                  <p className="text-xs text-muted">{q.field}</p>
                </Table.Cell>
                <Table.Cell>{q.advice}</Table.Cell>
                <Table.Cell>
                  <Meter aria-label="Confidence" className="w-32" size="sm" value={q.confidence} color={confidenceColor(q.confidence)}>
                    <Meter.Output className="text-xs" />
                    <Meter.Track>
                      <Meter.Fill />
                    </Meter.Track>
                  </Meter>
                </Table.Cell>
                <Table.Cell className="text-sm text-muted">{q.why}</Table.Cell>
                <Table.Cell>
                  <div className="flex justify-end gap-2">
                    <Button size="sm" variant="ghost" onPress={() => onChange(q)}>
                      Change
                    </Button>
                    <Button size="sm" variant="primary" onPress={() => onApprove(q)}>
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

/** Side sheet to rewrite a piece of advice before it goes to the farmer. */
function ChangeAdviceSheet({
  item,
  onClose,
  onSave,
}: {
  item: QueueItem | null
  onClose: () => void
  onSave: (item: QueueItem, advice: string, sms: boolean) => void
}) {
  return (
    <Sheet isOpen={item !== null} onOpenChange={(open) => !open && onClose()} placement="right">
      <Sheet.Backdrop>
        <Sheet.Content className="w-full max-w-md">
          <Sheet.Dialog>
            {/* Keyed by item so the form resets for each piece of advice. */}
            {item && <ChangeAdviceForm key={item.id} item={item} onSave={onSave} />}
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
  onSave: (item: QueueItem, advice: string, sms: boolean) => void
}) {
  const [advice, setAdvice] = useState(item.advice)
  const [sms, setSms] = useState(false)

  return (
    <>
      <Sheet.CloseTrigger />
      <Sheet.Header>
        <Sheet.Heading>Change advice</Sheet.Heading>
        <p className="text-sm text-muted">
          {item.farm} · {item.field}
        </p>
      </Sheet.Header>
      <Sheet.Body className="flex flex-col gap-5">
        <div className="flex flex-col gap-2">
          <Label htmlFor="advice-text">What the farmer will see</Label>
          <TextArea id="advice-text" rows={4} value={advice} onChange={(e) => setAdvice(e.target.value)} />
          <p className="text-xs text-muted">AI flagged it because: {item.why}</p>
        </div>
        <Switch isSelected={sms} onChange={setSms} className="flex-row items-center gap-3">
          <Switch.Control>
            <Switch.Thumb />
          </Switch.Control>
          <Switch.Content className="flex flex-col items-start gap-0.5 text-start">
            <Label>Send by SMS too</Label>
            <Description>For farmers who have not opened the app this week.</Description>
          </Switch.Content>
        </Switch>
      </Sheet.Body>
      <Sheet.Footer className="flex justify-end gap-2">
        <Sheet.Close>
          <Button variant="secondary">Cancel</Button>
        </Sheet.Close>
        <Button isDisabled={advice.trim() === ''} onPress={() => onSave(item, advice.trim(), sms)}>
          Send to farmer
        </Button>
      </Sheet.Footer>
    </>
  )
}
