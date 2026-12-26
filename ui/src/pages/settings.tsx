import { useEffect, useState } from 'react';
import { DEL, isMember, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtAgo, fmtShort, fmtTime, setTimezones } from '../format';
import { PALETTES, setPref, usePrefs } from '../prefs';
import { Banner, Button, confirm, CopyButton, Dialog, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Segmented, Select, SettingRow, Status, TextField, toast, useForm } from '../ui';
import { addPasskey, passkeysWork } from '../ui/passkey';
import { Protection } from './protection';
import { PanelDomain, RootAccess, VisitorPages } from './settings-server';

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
function NewPasskey({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: '', password: '' });
  return <FormDialog size="small" title="Add a passkey" submit="Continue" close={close} onSubmit={async () => { await addPasskey(f.v.name.trim(), f.v.password); toast('Passkey added'); void done(); }}>
    <p>Your device asks for a fingerprint, face or PIN. After that you can sign in here without a password or code.</p>
    <TextField label="Name" placeholder="My phone" maxLength={60} {...f.bind('name')} />
    <TextField label="Your password" type="password" autoComplete="current-password" required hint="Confirms that it is you." {...f.bind('password')} />
  </FormDialog>;
}
function Passkeys() {
  const q = useApi<{ passkeys: { id: number; name: string; rp_id: string; created_at: string | number; last_used: string | number | null }[]; rp_id: string | null }>('auth/passkeys');
  return (
    <Panel title="Passkeys" actions={passkeysWork() && q.data?.rp_id && <Button icon="add" onClick={() => { openDialog((close) => <NewPasskey close={close} done={q.reload} />); }}>Add a passkey</Button>}><Load q={q} rows={1}>{(d) => <>
      {(!d.rp_id || !passkeysWork()) && <Banner tone="info">Passkeys need a domain name with HTTPS. Open the panel at its own domain to add one.</Banner>}
      {d.passkeys.map((k) => <SettingRow key={k.id} title={k.name} hint={`For ${k.rp_id}. Added ${fmtShort(k.created_at as any)}. ${k.last_used ? `Last used ${fmtAgo(k.last_used as any)}` : 'Not used yet'}.`}><IconButton icon="delete" danger label={`Remove ${k.name}`} onClick={async () => { if (await confirm({ title: `Remove ${k.name}?`, body: 'It can no longer sign in here. Delete it on your device as well.', action: 'Remove', danger: true })) { await DEL(`auth/passkeys/${k.id}`); toast('Passkey removed'); await q.reload(); } }} /></SettingRow>)}
      {!d.passkeys.length && <SettingRow title="No passkeys" hint="Sign in with a fingerprint, face or device PIN instead of a password. A passkey works only at the domain it was made for." />}
    </>}</Load></Panel>
  );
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
      <Appearance /><SignIn /><Passkeys />{!isMember() && <><Protection /><Zone /><Entrance /><PanelDomain /><VisitorPages /><RootAccess /></>}
      <div className="muted small">RS Panel {health.version} on {health.hostname}.</div>
    </div>
  );
}
