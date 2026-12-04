import {
  Alert,
  Button,
  Card,
  Chip,
  Input,
  Label,
  ListBox,
  Select,
  Sheet,
  Skeleton,
  Tabs,
  TextArea,
  toast,
} from '@heroui/react'
import 'leaflet/dist/leaflet.css'
import { useEffect, useMemo, useState } from 'react'
// Markers take their class when created (react-leaflet does not update `className`), so it is a
// prop, not part of `pathOptions`; index.css colours them from the theme.
import { CircleMarker, MapContainer, Rectangle, TileLayer, Tooltip, useMap } from 'react-leaflet'
import { type AdvisedFarm, ApiError, type LatLon, type Outbreak, api } from './api'

// OpenStreetMap's tiles suit development and a small pilot; set VITE_MAP_TILES to a tile
// provider's URL for production (OSM's tile policy).
const TILES = import.meta.env.VITE_MAP_TILES ?? 'https://tile.openstreetmap.org/{z}/{x}/{y}.png'
const ATTRIBUTION = '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors'
// Cambodia, when there is nothing to show yet.
const HOME: [number, number] = [12.5, 104.9]

const RANGES = [
  { weeks: 2, label: '2 weeks' },
  { weeks: 4, label: '4 weeks' },
  { weeks: 8, label: '8 weeks' },
]

const when = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short' })

function reportedOn(o: Outbreak) {
  return o.reported_at ? when.format(new Date(o.reported_at)) : o.week
}

function where(o: Outbreak) {
  return o.advised ? [o.farm_name || 'Your farm', o.field_name].filter(Boolean).join(' · ') : 'Nearby farm (within ~11 km)'
}

/** `11:104` → its whole-degree square. */
function regionBounds(region: string): [[number, number], [number, number]] | null {
  const [lat, lon] = region.split(':').map(Number)
  if (!Number.isFinite(lat) || !Number.isFinite(lon)) return null
  return [
    [lat, lon],
    [lat + 1, lon + 1],
  ]
}

type Placed = { name: string; farm: string; field_id: string; location: LatLon }

/**
 * Outbreaks around the farms an agronomist advises (FR-15): reports from the last weeks in the
 * whole-degree regions their fields are in, on a map and as a list, and a form to report one.
 */
export function OutbreakMap({ farms }: { farms: AdvisedFarm[] }) {
  const [weeks, setWeeks] = useState(4)
  const [data, setData] = useState<{ items: Outbreak[]; regions: string[] } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [reporting, setReporting] = useState(false)

  useEffect(() => {
    let live = true
    api
      .outbreaks(weeks)
      .then((d) => {
        if (!live) return
        setData(d)
        setError(null)
      })
      .catch((e: unknown) => {
        if (live) setError(e instanceof ApiError ? e.message : 'Could not reach the server.')
      })
    return () => {
      live = false
    }
  }, [weeks, attempt])

  const fields: Placed[] = useMemo(
    () =>
      farms.flatMap((farm) =>
        farm.fields.flatMap((f) =>
          f.location ? [{ name: f.name, farm: farm.name, field_id: f.field_id, location: f.location }] : [],
        ),
      ),
    [farms],
  )

  const reported = (o: Outbreak) => {
    setReporting(false)
    setData((d) => d && { ...d, items: [o, ...d.items] })
    toast.success(`Outbreak reported: ${o.pest}`, { description: 'Agronomists advising farms in this region see it.' })
  }

  return (
    <Card>
      <Card.Header className="flex flex-row flex-wrap items-start justify-between gap-3">
        <div>
          <Card.Title>Outbreaks near your farms</Card.Title>
          <Card.Description>Pests and diseases reported in the regions your fields are in.</Card.Description>
        </div>
        <Button variant="secondary" onPress={() => setReporting(true)} isDisabled={fields.length === 0}>
          Report outbreak
        </Button>
      </Card.Header>
      <Card.Content className="flex flex-col gap-4">
        <Tabs variant="secondary" align="start" selectedKey={String(weeks)} onSelectionChange={(k) => setWeeks(Number(k))}>
          <Tabs.ListContainer>
            <Tabs.List aria-label="How far back">
              {RANGES.map((r) => (
                <Tabs.Tab key={r.weeks} id={String(r.weeks)}>
                  {r.label}
                  <Tabs.Indicator />
                </Tabs.Tab>
              ))}
            </Tabs.List>
          </Tabs.ListContainer>
        </Tabs>

        {error && (
          <Alert status="danger">
            <Alert.Indicator />
            <Alert.Content>
              <Alert.Title>Could not load outbreaks</Alert.Title>
              <Alert.Description>{error}</Alert.Description>
            </Alert.Content>
            <Button size="sm" variant="secondary" onPress={() => setAttempt((n) => n + 1)}>
              Try again
            </Button>
          </Alert>
        )}

        {fields.length === 0 && (
          <Alert>
            <Alert.Indicator />
            <Alert.Content>
              <Alert.Title>No field locations yet</Alert.Title>
              <Alert.Description>
                Outbreaks are shown around fields with a boundary. Farmers draw it when they add a field.
              </Alert.Description>
            </Alert.Content>
          </Alert>
        )}

        <div className="flex flex-wrap gap-2 text-xs text-muted" aria-hidden>
          <span className="flex items-center gap-1">
            <span className="size-3 rounded-full bg-accent" /> Your fields
          </span>
          <span className="flex items-center gap-1">
            <span className="size-3 rounded-full bg-danger" /> Outbreak on your farms
          </span>
          <span className="flex items-center gap-1">
            <span className="size-3 rounded-full border-2 border-danger" /> Outbreak nearby
          </span>
        </div>

        <MapContainer
          center={HOME}
          zoom={7}
          scrollWheelZoom={false}
          className="isolate z-0 h-96 w-full rounded-2xl"
          aria-label="Map of outbreaks near your farms. The same reports are listed below."
        >
          <TileLayer url={TILES} attribution={ATTRIBUTION} />
          {data?.regions.map((r) => {
            const b = regionBounds(r)
            return b && <Rectangle key={r} bounds={b} className="map-region" interactive={false} />
          })}
          {fields.map((f) => (
            <CircleMarker
              key={f.field_id}
              center={[f.location.lat, f.location.lon]}
              radius={6}
              className="map-field"
            >
              <Tooltip>
                {f.farm} · {f.name}
              </Tooltip>
            </CircleMarker>
          ))}
          {data?.items.map(
            (o) =>
              o.location && (
                <CircleMarker
                  key={`${o.region_id}/${o.week}/${o.reported_at}/${o.pest}`}
                  center={[o.location.lat, o.location.lon]}
                  radius={o.advised ? 10 : 14}
                  className={o.advised ? 'map-outbreak' : 'map-outbreak-nearby'}
                >
                  <Tooltip>
                    <strong>{o.pest}</strong>
                    <br />
                    {where(o)} · {reportedOn(o)}
                  </Tooltip>
                </CircleMarker>
              ),
          )}
          <FitTo fields={fields} items={data?.items ?? []} />
        </MapContainer>

        {data ? <OutbreakList items={data.items} weeks={weeks} /> : !error && <Skeleton className="h-24 rounded-2xl" />}
      </Card.Content>

      <ReportSheet open={reporting} fields={fields} onClose={() => setReporting(false)} onReported={reported} />
    </Card>
  )
}

/** Fits the map to the fields and reports whenever they change. */
function FitTo({ fields, items }: { fields: Placed[]; items: Outbreak[] }) {
  const map = useMap()
  const points = useMemo(
    () => [
      ...fields.map((f) => [f.location.lat, f.location.lon] as [number, number]),
      ...items.flatMap((o) => (o.location ? [[o.location.lat, o.location.lon] as [number, number]] : [])),
    ],
    [fields, items],
  )
  useEffect(() => {
    if (points.length > 0) map.fitBounds(points, { padding: [32, 32], maxZoom: 13 })
  }, [points, map])
  return null
}

function OutbreakList({ items, weeks }: { items: Outbreak[]; weeks: number }) {
  if (items.length === 0) {
    return <p className="py-2 text-sm text-muted">No outbreaks reported near your farms in the last {weeks} weeks.</p>
  }
  return (
    <ul className="flex flex-col divide-y divide-separator" aria-label="Reported outbreaks">
      {items.map((o) => (
        <li
          key={`${o.region_id}/${o.week}/${o.reported_at}/${o.pest}`}
          className="flex flex-wrap items-start justify-between gap-2 py-3"
        >
          <div className="min-w-0">
            <p className="font-semibold">{o.pest}</p>
            <p className="text-sm text-muted">{where(o)}</p>
            {o.note && <p className="text-sm">“{o.note}”</p>}
          </div>
          <div className="flex items-center gap-2">
            <Chip size="sm" variant="soft" color={o.advised ? 'danger' : 'warning'}>
              {o.advised ? 'Your farm' : 'Nearby'}
            </Chip>
            <Chip size="sm" variant="soft">
              {o.source === 'photo' ? `Photo, ${Math.round(o.confidence * 100)}%` : 'Confirmed'}
            </Chip>
            <span className="text-xs text-muted">{reportedOn(o)}</span>
          </div>
        </li>
      ))}
    </ul>
  )
}

function ReportSheet({
  open,
  fields,
  onClose,
  onReported,
}: {
  open: boolean
  fields: Placed[]
  onClose: () => void
  onReported: (o: Outbreak) => void
}) {
  return (
    <Sheet isOpen={open} onOpenChange={(o) => !o && onClose()} placement="right">
      <Sheet.Backdrop>
        <Sheet.Content className="w-full max-w-md">
          <Sheet.Dialog>{open && <ReportForm fields={fields} onReported={onReported} />}</Sheet.Dialog>
        </Sheet.Content>
      </Sheet.Backdrop>
    </Sheet>
  )
}

function ReportForm({ fields, onReported }: { fields: Placed[]; onReported: (o: Outbreak) => void }) {
  const [fieldId, setFieldId] = useState<string | null>(fields.length === 1 ? fields[0].field_id : null)
  const [pest, setPest] = useState('')
  const [note, setNote] = useState('')
  const [saving, setSaving] = useState(false)

  const save = async () => {
    if (!fieldId) return
    setSaving(true)
    try {
      onReported(await api.reportOutbreak(fieldId, pest.trim(), note.trim()))
    } catch (e) {
      toast.danger('Could not report the outbreak', {
        description: e instanceof ApiError ? e.message : 'Check your connection and try again.',
      })
    } finally {
      setSaving(false)
    }
  }

  return (
    <>
      <Sheet.CloseTrigger />
      <Sheet.Header>
        <Sheet.Heading>Report outbreak</Sheet.Heading>
        <p className="text-sm text-muted">
          For a pest or disease you confirmed. Agronomists of other farms in the same region see it within about 11
          km, without the field or your note.
        </p>
      </Sheet.Header>
      <Sheet.Body className="flex flex-col gap-5">
        <Select
          placeholder="Choose a field"
          value={fieldId}
          onChange={(k) => setFieldId(k === null ? null : String(k))}
          fullWidth
        >
          <Label>Field</Label>
          <Select.Trigger>
            <Select.Value />
            <Select.Indicator />
          </Select.Trigger>
          <Select.Popover>
            <ListBox>
              {fields.map((f) => (
                <ListBox.Item key={f.field_id} id={f.field_id} textValue={`${f.farm} · ${f.name}`}>
                  {f.farm} · {f.name}
                </ListBox.Item>
              ))}
            </ListBox>
          </Select.Popover>
        </Select>
        <div className="flex flex-col gap-2">
          <Label htmlFor="outbreak-pest">Pest or disease</Label>
          <Input
            id="outbreak-pest"
            maxLength={80}
            placeholder="Brown planthopper"
            value={pest}
            onChange={(e) => setPest(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-2">
          <Label htmlFor="outbreak-note">Note (for this farm's agronomists)</Label>
          <TextArea
            id="outbreak-note"
            rows={3}
            maxLength={500}
            placeholder="How much of the field, what you advised"
            value={note}
            onChange={(e) => setNote(e.target.value)}
          />
        </div>
      </Sheet.Body>
      <Sheet.Footer className="flex justify-end gap-2">
        <Sheet.Close>
          <Button variant="secondary">Cancel</Button>
        </Sheet.Close>
        <Button isPending={saving} isDisabled={!fieldId || pest.trim() === ''} onPress={() => void save()}>
          Report
        </Button>
      </Sheet.Footer>
    </>
  )
}
