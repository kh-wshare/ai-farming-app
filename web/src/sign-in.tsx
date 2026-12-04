import { Alert, Button, Card, Input, InputOTP, Label, REGEXP_ONLY_DIGITS } from '@heroui/react'
import { useState } from 'react'
import { ApiError, api, signOut, type User } from './api'

/** Phone and one-time code sign-in (FR-01). The dashboard is for agronomists only. */
export function SignIn({ onSignedIn }: { onSignedIn: (user: User) => void }) {
  const [phone, setPhone] = useState('')
  const [sentTo, setSentTo] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const run = async (work: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await work()
    } catch (e) {
      setError(e instanceof ApiError ? e.message : 'Could not reach the server. Try again.')
    } finally {
      setBusy(false)
    }
  }

  const sendCode = () =>
    run(async () => {
      await api.requestCode(phone.trim())
      setSentTo(phone.trim())
      setCode('')
    })

  const verify = (value: string) =>
    run(async () => {
      const user = await api.verify(sentTo ?? '', value)
      if (user.role !== 'agronomist') {
        signOut()
        setSentTo(null)
        throw new ApiError(403, 'forbidden', 'This dashboard is for agronomists. Farmers use the mobile app.')
      }
      onSignedIn(user)
    })

  return (
    <main className="flex min-h-screen items-center justify-center p-4">
      <Card className="w-full max-w-sm">
        <Card.Header>
          <Card.Title className="text-xl">Agronomist dashboard</Card.Title>
          <Card.Description>
            {sentTo ? `Enter the 6-digit code sent to ${sentTo}.` : 'Sign in with your phone number.'}
          </Card.Description>
        </Card.Header>
        <Card.Content className="flex flex-col gap-4">
          {error && (
            <Alert status="danger">
              <Alert.Indicator />
              <Alert.Content>
                <Alert.Description>{error}</Alert.Description>
              </Alert.Content>
            </Alert>
          )}
          {sentTo === null ? (
            <form
              className="flex flex-col gap-3"
              onSubmit={(e) => {
                e.preventDefault()
                void sendCode()
              }}
            >
              <div className="flex flex-col gap-2">
                <Label htmlFor="phone">Phone number</Label>
                <Input
                  id="phone"
                  type="tel"
                  autoComplete="tel"
                  placeholder="+855 12 345 678"
                  value={phone}
                  onChange={(e) => setPhone(e.target.value)}
                />
              </div>
              <Button type="submit" isPending={busy} isDisabled={phone.trim().length < 8}>
                Send code
              </Button>
            </form>
          ) : (
            <div className="flex flex-col gap-3">
              <InputOTP
                aria-label="Sign-in code"
                maxLength={6}
                pattern={REGEXP_ONLY_DIGITS}
                value={code}
                onChange={setCode}
                onComplete={(v: string) => void verify(v)}
                isDisabled={busy}
                autoFocus
              >
                <InputOTP.Group>
                  {[0, 1, 2].map((i) => (
                    <InputOTP.Slot key={i} index={i} />
                  ))}
                </InputOTP.Group>
                <InputOTP.Separator />
                <InputOTP.Group>
                  {[3, 4, 5].map((i) => (
                    <InputOTP.Slot key={i} index={i} />
                  ))}
                </InputOTP.Group>
              </InputOTP>
              <div className="flex justify-between gap-2">
                <Button variant="ghost" onPress={() => setSentTo(null)} isDisabled={busy}>
                  Change number
                </Button>
                <Button variant="secondary" onPress={() => void sendCode()} isDisabled={busy}>
                  Send again
                </Button>
              </div>
            </div>
          )}
        </Card.Content>
      </Card>
    </main>
  )
}
