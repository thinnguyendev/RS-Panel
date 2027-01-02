import { useState } from 'react';
import { GET, POST, type ApiError } from '../api';
import { Banner, Button, TextField, useForm } from '../ui';
import { passkeysWork, signInWithPasskey } from '../ui/passkey';
import { FrameCaptcha, PictureCaptcha, type CaptchaInfo } from '../ui/captcha';

export default function Auth({ setup, hostname, captcha, passkeys, done }: { setup: boolean; hostname?: string; captcha?: CaptchaInfo | null; passkeys?: boolean; done: () => Promise<unknown> }) {
  const f = useForm({ username: '', password: '', repeat: '', totp: '' });
  const [methods, setMethods] = useState<string[] | null>(null);
  const [sent, setSent] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [asked, setAsked] = useState(captcha ?? null);
  const [passed, setPassed] = useState(false);
  const [picture, setPicture] = useState('');
  const [round, setRound] = useState(0);
  const [checking, setChecking] = useState(false);
  const wanted = !setup && !passed ? asked : null;

  const submit = async (token?: string, mail?: boolean) => {
    setError(null);
    if (setup && f.v.password !== f.v.repeat) return setError('The two passwords do not match.');
    if (wanted && wanted.provider !== 'simple' && !token) return setChecking(true);
    setChecking(false);
    setBusy(true);
    try {
      const { username, password, totp } = f.v;
      if (setup) await POST('auth/bootstrap', { username: username.trim(), password });
      else await POST('auth/login', { username: username.trim(), password, totp: methods && !mail ? totp.trim() : undefined, send_email: mail || undefined, captcha: token ?? (wanted ? picture : undefined) });
      await done();
    } catch (e) {
      const { message } = e as ApiError;
      // The answer is spent, and the captcha may appear or go away after a failure.
      setRound((n) => n + 1);
      if (message.startsWith('second_required:')) {
        const list = message.slice(16).split(',');
        setMethods(list); setPassed(true);
        // With email alone there is nothing to choose.
        if (list.length === 1 && list[0] === 'email' && !sent) return void submit(undefined, true);
      } else if (message.startsWith('email_sent:')) { setSent(message.slice(11)); setPassed(true); } else {
        if (message === 'captcha_required') setPassed(false);
        setError(message === 'captcha_required' ? 'Complete the captcha to sign in.' : message);
        if (!setup) await GET('auth/status').then((s) => setAsked(s.captcha ?? null)).catch(() => {});
      }
    } finally { setBusy(false); }
  };
  if (checking && wanted) {
    return (
      <main className="auth"><div className="auth-card check">
        <div><h1>Confirm you are human</h1><div className="muted">Signing in as {f.v.username}</div></div>
        <FrameCaptcha provider={wanted.provider} siteKey={wanted.site_key} onToken={(t) => { if (t) void submit(t); }} />
        <Button kind="text" onClick={() => setChecking(false)}>Back</Button>
      </div></main>
    );
  }
  return (
    <main className="auth">
      <form className="auth-card" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
        <img src="./icon.svg" alt="" />
        <div><h1>{setup ? 'Create the first administrator' : 'Sign in'}</h1>{hostname && <div className="muted">{hostname}</div>}</div>
        {error && <Banner tone="bad">{error}</Banner>}
        <TextField label="Username" {...f.bind('username')} autoComplete="username" autoFocus required />
        <TextField label="Password" type="password" {...f.bind('password')} autoComplete={setup ? 'new-password' : 'current-password'} minLength={setup ? 10 : undefined} hint={setup ? 'At least 10 characters.' : undefined} required />
        {setup && <TextField label="Repeat password" type="password" {...f.bind('repeat')} autoComplete="new-password" required />}
        {methods && <TextField label="Code" mono {...f.bind('totp')} autoComplete="one-time-code" maxLength={14} autoFocus required hint={sent ? `Sent to ${sent}. It works for 10 minutes.` : methods.includes('app') ? '6 digits from your authenticator app, or a recovery code.' : 'From the email, or a recovery code.'} />}
        {methods?.includes('email') && <Button icon="mail" onClick={() => submit(undefined, true)}>{sent ? 'Send another code' : 'Send me a code by email'}</Button>}
        {wanted?.provider === 'simple' && <PictureCaptcha round={round} onChange={setPicture} />}
        <Button type="submit" kind="filled" busy={busy}>{setup ? 'Create account' : 'Sign in'}</Button>
        {!setup && passkeys && passkeysWork() && <Button icon="fingerprint" onClick={async () => {
          setError(null);
          try { if (await signInWithPasskey()) await done(); } catch (e) { setError((e as Error).message); }
        }}>Sign in with a passkey</Button>}
      </form>
    </main>
  );
}

/** Somebody came from a linked panel. The ticket works once, for a minute, so it is used by a click. */
export function LinkedSignIn({ ticket, hostname, done }: { ticket: string; hostname?: string; done: () => Promise<unknown> }) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <main className="auth">
      <form className="auth-card" onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        try { await POST('auth/linked', { ticket }); await done(); } catch (x) { setError((x as Error).message); setBusy(false); }
      }}>
        <img src="./icon.svg" alt="" />
        <div><h1>Open this panel</h1><div className="muted">{hostname ?? 'You come from a linked panel.'}</div></div>
        {error ? <Banner tone="bad">{error}</Banner> : <p>A linked panel sent you here. You will be signed in as the administrator who allowed the link.</p>}
        {!error && <Button type="submit" kind="filled" busy={busy}>Continue</Button>}
        <Button kind="text" onClick={done}>{error ? 'Go to sign-in' : 'Cancel'}</Button>
      </form>
    </main>
  );
}

/** A sub account starts with a password its administrator knows; replace it before anything else. */
export function FirstPassword({ username, done }: { username: string; done: () => Promise<unknown> }) {
  const f = useForm({ current: '', next: '', repeat: '' });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <main className="auth">
      <form className="auth-card" onSubmit={async (e) => {
        e.preventDefault();
        if (f.v.next !== f.v.repeat) return setError('The two new passwords do not match.');
        setError(null);
        setBusy(true);
        try { await POST('auth/password', { current: f.v.current, new: f.v.next }); await done(); } catch (x) { setError((x as Error).message); } finally { setBusy(false); }
      }}>
        <img src="./icon.svg" alt="" />
        <div><h1>Choose your own password</h1><div className="muted">The one you were given is known to somebody else.</div></div>
        {error && <Banner tone="bad">{error}</Banner>}
        <input type="text" name="username" autoComplete="username" value={username} readOnly hidden />
        <TextField label="Password you were given" type="password" autoComplete="current-password" required autoFocus {...f.bind('current')} />
        <TextField label="New password" type="password" autoComplete="new-password" required minLength={10} hint="At least 10 characters." {...f.bind('next')} />
        <TextField label="Repeat new password" type="password" autoComplete="new-password" required {...f.bind('repeat')} />
        <Button type="submit" kind="filled" busy={busy}>Save and continue</Button>
      </form>
    </main>
  );
}
