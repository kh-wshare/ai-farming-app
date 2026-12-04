// Sample data until the review-queue and outbreak endpoints exist (FR-15, UC-4). Shapes match the
// design canvas.

export type AdviceKind = 'disease' | 'water' | 'fertilizer'

export type QueueItem = {
  id: string
  farm: string
  field: string
  kind: AdviceKind
  advice: string
  /** 0–100. */
  confidence: number
  why: string
}

export const summary = [
  { label: 'Farms advised', value: '42', note: '118 fields · 96 with sensors' },
  { label: 'Waiting for your review', value: '7', note: 'Low-confidence AI advice', tone: 'text-danger' },
  { label: 'Advice accepted (7 days)', value: '81%', note: 'Up from 74% last week' },
  { label: 'Active outbreaks', value: '2', note: 'Rice blast, brown planthopper', tone: 'text-warning' },
]

export const outbreaks = 'Rice blast in Takeo (5 farms) and brown planthopper in Prey Veng (3 farms).'

export const queue: QueueItem[] = [
  {
    id: 'q1',
    farm: 'Farm 12',
    field: 'River plot · rice',
    kind: 'disease',
    advice: 'Rice blast — remove leaves',
    confidence: 81,
    why: 'Farmer asked for review',
  },
  {
    id: 'q2',
    farm: 'Farm 7',
    field: 'East block · maize',
    kind: 'water',
    advice: 'Water 2,400 L',
    confidence: 64,
    why: 'Sensors disagree by 12 pts',
  },
  {
    id: 'q3',
    farm: 'Farm 31',
    field: 'Garden · chili',
    kind: 'fertilizer',
    advice: 'Fertilizer: NPK 15-15-15',
    confidence: 58,
    why: 'No soil test on file',
  },
  {
    id: 'q4',
    farm: 'Farm 4',
    field: 'North paddy · rice',
    kind: 'water',
    advice: 'Wait — rain likely',
    confidence: 72,
    why: 'Forecast models disagree',
  },
]
