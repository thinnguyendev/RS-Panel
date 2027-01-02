/** Two-step sign-in: an authenticator app, codes by email, recovery codes. */
import { useState } from 'react';
import { isMember, POST, useApi } from '../api';
import { go } from '../router';
import { Button, CopyButton, Dialog, FormDialog, Load, openDialog, SettingRow, Status, TextField, toast, useForm } from '../ui';

interface Second { app: boolean; email: string | null; recovery_left: number; mail_ready: boolean }
type P = { close: () => void; done: () => Promise<void> };
const CODE = { mono: true, required: true, autoComplete: 'one-time-code' } as const;

function showRecovery(codes: string[] | null | undefined) {
  if (!codes) return;
  const text = codes.join('\n');
  openDialog((close) => (
    <Dialog title="Recovery codes" close={close} sticky size="small" actions={<Button kind="filled" onClick={close}>I have saved them</Button>}>
      <p>Each of these signs you in once when your phone or mailbox is out of reach. Keep them somewhere safe; they are shown only now.</p>
      <pre className="mono codes">{text}</pre>
      <div className="row"><CopyButton text={text} label="Copy all" /><Button icon="download" onClick={() => {
        const a = document.createElement('a');
        a.href = URL.createObjectURL(new Blob([`RS Panel recovery codes for ${location.host}\n\n${text}\n`], { type: 'text/plain' }));
        a.download = 'rspanel-recovery-codes.txt';
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 1000);
      }}>Download</Button></div>
    </Dialog>
  ));
}

function AppOn({ close, done }: P) {
  const [s, setS] = useState<{ qr_svg: string; secret: string } | null>(null);
  const f = useForm({ password: '', code: '' });
  if (!s) return (
    <FormDialog size="small" title="Authenticator app" submit="Continue" close={close} onSubmit={async () => { setS(await POST('auth/totp/setup', { password: f.v.password })); throw new Error(''); }}>
      <TextField label="Your password" type="password" autoComplete="current-password" required autoFocus hint="Confirms that it is you." {...f.bind('password')} />
    </FormDialog>
  );
  return (
    <FormDialog size="small" title="Set up an authenticator app" submit="Turn on" close={close} onSubmit={async () => { const r = await POST('auth/totp/enable', { code: f.v.code.replace(/\s/g, '') }); toast('Two-step sign-in is on'); void done(); showRecovery(r.recovery); }}>
      <p>Scan this with Google Authenticator, Authy, 1Password, Microsoft Authenticator or another app, or enter the key by hand. Then type the code it shows.</p>
      <><div className="qr" dangerouslySetInnerHTML={{ __html: s.qr_svg }} /><div className="row"><span className="mono break grow">{s.secret}</span><CopyButton text={s.secret} label="Copy key" /></div></>
      <TextField label="6-digit code" {...CODE} inputMode="numeric" maxLength={7} {...f.bind('code')} />
    </FormDialog>
  );
}

function EmailOn({ close, done }: P) {
  const f = useForm({ password: '', email: '', code: '' });
  const [sent, setSent] = useState(false);
  return (
    <FormDialog size="small" title="Codes by email" submit={sent ? 'Turn on' : 'Send code'} close={close} onSubmit={async () => {
      if (!sent) { await POST('auth/email/setup', { password: f.v.password, email: f.v.email.trim() }); setSent(true); throw new Error(''); }
      const r = await POST('auth/email/enable', { email: f.v.email.trim(), code: f.v.code.trim() });
      toast('Codes by email are on'); void done(); showRecovery(r.recovery);
    }}>
      <TextField label="Email" type="email" required disabled={sent} autoFocus {...f.bind('email')} />
      {!sent ? <TextField label="Your password" type="password" autoComplete="current-password" required hint="Confirms that it is you." {...f.bind('password')} />
        : <TextField label="6-digit code" {...CODE} inputMode="numeric" maxLength={7} autoFocus hint="It was just sent. Look in the spam folder too." {...f.bind('code')} />}
    </FormDialog>
  );
}

/** Password and one more code, before something is taken away or replaced. */
function Proof({ s, title, submit, danger, run, close }: { s: Second; title: string; submit: string; danger?: boolean; run: (b: object) => Promise<unknown>; close: () => void }) {
  const f = useForm({ password: '', code: '' });
  return (
    <FormDialog size="small" title={title} submit={submit} danger={danger} close={close} onSubmit={() => run({ password: f.v.password, code: f.v.code.trim() })}>
      <TextField label="Password" type="password" autoComplete="current-password" required autoFocus {...f.bind('password')} />
      <TextField label="Code" {...CODE} maxLength={14} hint={s.app ? 'From your authenticator app, or a recovery code.' : 'From the email, or a recovery code.'} {...f.bind('code')} />
      {s.email && <div><Button icon="mail" onClick={async () => { const r = await POST('auth/second/send'); toast(`Code sent to ${r.sent}`); }}>Send a code by email</Button></div>}
    </FormDialog>
  );
}

export function TwoStep() {
  const q = useApi<Second>('auth/second');
  return <Load q={q} rows={2}>{(s) => {
    const off = (title: string, path: string) => () => { openDialog((close) => <Proof s={s} title={title} submit="Turn off" danger close={close} run={async (b) => { await POST(path, b); toast('Turned off'); void q.reload(); }} />); };
    const state = (on: boolean) => <Status tone={on ? 'ok' : s.app || s.email ? 'neutral' : 'warn'}>{on ? 'On' : 'Off'}</Status>;
    return <>
      <SettingRow title={<span className="row">Authenticator app{state(s.app)}</span>} hint="A code from Google Authenticator, Authy and similar apps at every sign-in."><Button kind={s.app ? 'outlined' : 'tonal'} onClick={s.app ? off('Turn off the authenticator app', 'auth/totp/disable') : () => { openDialog((close) => <AppOn close={close} done={q.reload} />); }}>{s.app ? 'Turn off' : 'Set up'}</Button></SettingRow>
      <SettingRow title={<span className="row">Codes by email{state(!!s.email)}</span>} hint={s.email ? `Sent to ${s.email}.` : s.mail_ready ? 'A code to your mailbox. An app is safer, and works when mail does not.' : isMember() ? 'The administrator has not set up outgoing mail yet.' : 'Outgoing mail has to be set up first.'}>
        {s.email ? <Button onClick={off('Turn off codes by email', 'auth/email/disable')}>Turn off</Button> : s.mail_ready ? <Button kind="tonal" onClick={() => { openDialog((close) => <EmailOn close={close} done={q.reload} />); }}>Set up</Button> : !isMember() && <Button onClick={() => go('/alerts')}>Set up mail</Button>}</SettingRow>
      {(s.app || s.email) && <SettingRow title={<span className="row">Recovery codes{s.recovery_left < 3 && <Status tone="warn">{s.recovery_left} left</Status>}</span>} hint={`${s.recovery_left} unused. New codes replace the old ones.`}><Button onClick={() => { openDialog((close) => <Proof s={s} title="New recovery codes" submit="Make new codes" close={close} run={async (b) => { const r = await POST('auth/recovery', b); void q.reload(); showRecovery(r.recovery); }} />); }}>New codes</Button></SettingRow>}
    </>;
  }}</Load>;
}
