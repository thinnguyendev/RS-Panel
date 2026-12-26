import { useEffect, useState } from 'react';
import { POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtTime, setTimezones } from '../format';
import { PALETTES, setPref, usePrefs } from '../prefs';
import { Banner, Button, confirm, CopyButton, Dialog, FormDialog, FormGrid, Load, openDialog, Panel, Segmented, Select, SettingRow, Status, TextField, toast, useForm } from '../ui';

function Appearance() {
  const p = usePrefs();
  const names: Record<string, string> = { ocean: 'Blue', indigo: 'Indigo', teal: 'Teal', emerald: 'Green', slate: 'Slate', terracotta: 'Terracotta', amber: 'Amber', crimson: 'Crimson', monochrome: 'Mono' };
  return (
    <Panel title="Appearance" meta="Saved in this browser">
      <SettingRow title="Theme"><Segmented label="Theme" value={p.theme} onChange={(v) => setPref('theme', v)} items={[{ id: 'system', label: 'Automatic' }, { id: 'light', label: 'Light' }, { id: 'dark', label: 'Dark' }]} /></SettingRow>
      <SettingRow title="Density" hint="Compact shows more rows. Touch screens always get larger targets."><Segmented label="Density" value={p.density} onChange={(v) => setPref('density', v)} items={[{ id: 'compact', label: 'Compact' }, { id: 'comfortable', label: 'Comfortable' }]} /></SettingRow>
      <div className="panel-pad"><div className="strong">Colour</div><div className="swatches" role="radiogroup" aria-label="Colour">
        {PALETTES.map((c) => <button key={c} type="button" role="radio" aria-checked={p.palette === c} onClick={() => setPref('palette', c)}><i data-palette={c} data-theme={document.documentElement.dataset.theme} />{names[c]}</button>)}
      </div></div>
    </Panel>
  );
}
function Zone() {
  const { refresh } = useSession();
  const prefs = useApi('prefs');
  const zones = useApi<{ zones: string[] }>('timezones');
  return <Panel title="Dates and times" pad><Load q={prefs} rows={2}>{(p: any) => <Load q={zones} rows={2}>{(z) => <Select label="Show times in" value={p.timezone} hint={`Now ${fmtTime(Date.now())}. The server's own clock uses ${p.server_timezone}; change that under System.`} options={z.zones} onChange={async (timezone) => { try { await PUT('prefs', { timezone }); setTimezones(timezone); toast('Time zone saved'); refresh(); await prefs.reload(); } catch (e) { toast((e as Error).message, 'error'); } }} />}</Load>}</Load></Panel>;
}
function TotpOn({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const [s, setS] = useState<{ qr_svg: string; secret: string } | null>(null);
  const [error, setError] = useState('');
  const f = useForm({ code: '' });
  useEffect(() => { POST('auth/totp/setup').then(setS).catch((e) => setError((e as Error).message)); }, []);
  if (error) return <Dialog title="Two-step sign-in" close={close}><Banner tone="bad">{error}</Banner></Dialog>;
  return (
    <FormDialog size="small" title="Turn on two-step sign-in" submit="Turn on" close={close} disabled={!s} onSubmit={async () => { await POST('auth/totp/enable', { code: f.v.code.replace(/\s/g, '') }); toast('Two-step sign-in is on'); void done(); }}>
      <p>Scan this with an authenticator app, then enter the code it shows.</p>
      {s && <><div className="qr" dangerouslySetInnerHTML={{ __html: s.qr_svg }} /><div className="row"><span className="mono break grow">{s.secret}</span><CopyButton text={s.secret} label="Copy secret" /></div></>}
      <TextField label="6-digit code" mono required inputMode="numeric" autoComplete="one-time-code" maxLength={7} {...f.bind('code')} />
    </FormDialog>
  );
}
function TotpOff({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ password: '', code: '' });
  return <FormDialog size="small" title="Turn off two-step sign-in" submit="Turn off" danger close={close} onSubmit={async () => { await POST('auth/totp/disable', { password: f.v.password, code: f.v.code.replace(/\s/g, '') }); toast('Two-step sign-in is off'); void done(); }}><TextField label="Password" type="password" autoComplete="current-password" required {...f.bind('password')} /><TextField label="Authenticator code" mono required inputMode="numeric" maxLength={7} {...f.bind('code')} /></FormDialog>;
}
function Password({ close }: { close: () => void }) {
  const f = useForm({ current: '', next: '', repeat: '' });
  return <FormDialog size="small" title="Change password" submit="Change password" close={close} onSubmit={async () => { if (f.v.next !== f.v.repeat) throw new Error('The two new passwords do not match.'); await POST('auth/password', { current: f.v.current, new: f.v.next }); toast('Password changed'); }}><TextField label="Current password" type="password" autoComplete="current-password" required autoFocus {...f.bind('current')} /><TextField label="New password" type="password" autoComplete="new-password" required minLength={10} hint="At least 10 characters." {...f.bind('next')} /><TextField label="Repeat new password" type="password" autoComplete="new-password" required {...f.bind('repeat')} /></FormDialog>;
}
function SignIn() {
  const me = useApi('auth/me');
  return <Panel title="Your sign-in"><Load q={me} rows={2}>{(m: any) => <>
    <SettingRow title="Password" hint={`Signed in as ${m.username}`}><Button onClick={() => { openDialog((close) => <Password close={close} />); }}>Change</Button></SettingRow>
    <SettingRow title={<span className="row">Two-step sign-in<Status tone={m.totp_enabled ? 'ok' : 'warn'}>{m.totp_enabled ? 'On' : 'Off'}</Status></span>} hint="Ask for a code from an authenticator app at sign-in."><Button kind={m.totp_enabled ? 'outlined' : 'tonal'} onClick={() => { openDialog((close) => (m.totp_enabled ? <TotpOff close={close} done={me.reload} /> : <TotpOn close={close} done={me.reload} />)); }}>{m.totp_enabled ? 'Turn off' : 'Turn on'}</Button></SettingRow>
  </>}</Load></Panel>;
}
function Entrance() {
  const q = useApi('entrance');
  const f = useForm({ path: '' });
  return (
    <Panel title="Panel address" pad><Load q={q} rows={2}>{(e: any) => (
      <>
        <div className="row"><span className="mono break grow">{e.url || e.entrance || '/'}</span><CopyButton text={e.url || location.href.split('#')[0]!} label="Copy address" /></div>
        {e.can_rotate && <>
          <FormGrid><TextField label="New secret path" mono placeholder="Leave empty for a random one" hint="Only people who know this path can reach the sign-in page." {...f.bind('path')} /></FormGrid>
          <div className="row"><Button onClick={async () => {
            if (!(await confirm({ title: 'Change the panel address?', body: 'The current address stops working and the panel restarts. Save the new address before you close it.', action: 'Change address', danger: true }))) return;
            const path = f.v.path.trim();
            const r = await POST('entrance/rotate', path ? { path } : { generate: true });
            openDialog((close) => <Dialog title="New panel address" close={close} sticky><p>Save this address now. The old one no longer works.</p><div className="row"><a className="mono break grow" href={r.url}>{r.url}</a><CopyButton text={r.url} /></div></Dialog>);
          }}>Change address</Button></div>
        </>}
      </>
    )}</Load></Panel>
  );
}
export default function Settings() {
  const { health } = useSession();
  return (
    <div className="stack narrow">
      <Appearance /><SignIn /><Zone /><Entrance />
      <div className="muted small">RS Panel {health.version} on {health.hostname}.</div>
    </div>
  );
}
