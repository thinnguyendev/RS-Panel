import { useState } from 'react';
import { ApiError, POST } from '../api';
import { Banner, Button, TextField, useForm } from '../ui';

export default function Auth({ setup, hostname, done }: { setup: boolean; hostname?: string; done: () => Promise<unknown> }) {
  const f = useForm({ username: '', password: '', repeat: '', totp: '' });
  const [needCode, setNeedCode] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setError(null);
    if (setup && f.v.password !== f.v.repeat) return setError('The two passwords do not match.');
    setBusy(true);
    try {
      const { username, password, totp } = f.v;
      if (setup) await POST('auth/bootstrap', { username: username.trim(), password });
      else await POST('auth/login', { username: username.trim(), password, totp: needCode ? totp.replace(/\s/g, '') : undefined });
      await done();
    } catch (e) {
      if (/totp_required/.test((e as ApiError).message)) setNeedCode(true);
      else setError((e as Error).message);
    } finally { setBusy(false); }
  };
  return (
    <main className="auth">
      <form onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        <img src="./icon.svg" alt="" />
        <div><h1>{setup ? 'Create the first administrator' : 'Sign in'}</h1>{hostname && <div className="muted">{hostname}</div>}</div>
        {error && <Banner tone="bad">{error}</Banner>}
        <TextField label="Username" {...f.bind('username')} autoComplete="username" autoFocus required />
        <TextField label="Password" type="password" {...f.bind('password')} autoComplete={setup ? 'new-password' : 'current-password'} minLength={setup ? 10 : undefined} hint={setup ? 'At least 10 characters.' : undefined} required />
        {setup && <TextField label="Repeat password" type="password" {...f.bind('repeat')} autoComplete="new-password" required />}
        {needCode && <TextField label="Authenticator code" mono {...f.bind('totp')} inputMode="numeric" autoComplete="one-time-code" maxLength={7} autoFocus required hint="6 digits from your authenticator app." />}
        <Button type="submit" kind="filled" busy={busy}>{setup ? 'Create account' : 'Sign in'}</Button>
      </form>
    </main>
  );
}
