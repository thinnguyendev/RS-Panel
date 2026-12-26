/** Connect a Google account for backup copies. */
import { useEffect, useState } from 'react';
import { DEL, POST, type Query } from '../api';
import { fmtBytes } from '../format';
import { Banner, Button, confirm, CopyButton, Dialog, FormDialog, LinkButton, Load, openDialog, Panel, SettingRow, Spinner, Status, TextField, toast, useForm } from '../ui';

export interface Drive { client_id: string; has_secret: boolean; connected: boolean; email: string; default_folder: string }

function Setup({ d, close, done }: { d: Drive; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ client_id: d.client_id, client_secret: '' });
  return (
    <FormDialog title="Connect Google Drive" submit="Continue" close={close} onSubmit={async () => {
      const r = await POST('drive/connect', f.v);
      openDialog((c) => <Approve r={r} close={c} done={done} />);
    }}>
      <p>You use your own Google app, so nobody else is between this server and your Drive. It takes a few minutes, once:</p>
      <ol className="steps">
        <li>In the <a href="https://console.cloud.google.com/apis/library/drive.googleapis.com" target="_blank" rel="noopener noreferrer">Google Cloud console</a>, create a project and enable the <b>Google Drive API</b>.</li>
        <li>Under <a href="https://console.cloud.google.com/auth/audience" target="_blank" rel="noopener noreferrer">Google Auth Platform</a>, set up the app as <b>External</b> and press <b>Publish app</b>. While it is in “Testing”, Google ends the connection after 7 days.</li>
        <li>Under <a href="https://console.cloud.google.com/auth/clients" target="_blank" rel="noopener noreferrer">Clients</a>, create a client of the type <b>TVs and Limited Input devices</b> and copy both values here.</li>
      </ol>
      <TextField label="Client ID" mono required autoFocus placeholder="….apps.googleusercontent.com" {...f.bind('client_id')} />
      <TextField label="Client secret" type="password" autoComplete="new-password" required={!d.has_secret} hint={d.has_secret ? 'Leave empty to keep the current one.' : undefined} {...f.bind('client_secret')} />
      <p className="muted small">The panel can only reach files it created itself, not the rest of your Drive.</p>
    </FormDialog>
  );
}
function Approve({ r, close, done }: { r: { user_code: string; url: string; interval: number }; close: () => void; done: () => Promise<void> }) {
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true, timer = 0;
    const tick = async () => {
      try {
        const a = await POST('drive/poll');
        if (!live) return;
        if (a.connected) { toast(`Connected${a.email ? ` to ${a.email}` : ''}`); close(); void done(); return; }
        timer = window.setTimeout(tick, (r.interval + 1) * 1000);
      } catch (e) { if (live) setError((e as Error).message); }
    };
    timer = window.setTimeout(tick, r.interval * 1000);
    return () => { live = false; clearTimeout(timer); };
    // eslint-disable-next-line
  }, []);
  return (
    <Dialog size="small" sticky title="Approve in Google" close={close}>
      {error ? <Banner tone="bad">{error}</Banner> : <>
        <p>Open Google's page on any device, enter this code and allow access to Google Drive.</p>
        <div className="row"><span className="drive-code mono grow">{r.user_code}</span><CopyButton text={r.user_code} label="Copy code" /></div>
        <div className="row"><LinkButton href={r.url} external kind="filled" icon="open_in_new">Open {r.url.replace('https://www.', '')}</LinkButton></div>
        <div className="row muted"><Spinner /> Waiting for your approval</div>
        <p className="muted small">Google may say the app is not verified. It is your own app: choose Advanced, then continue.</p>
      </>}
    </Dialog>
  );
}

export const openDriveSetup = (d: Drive, done: () => Promise<void>) => { openDialog((close) => <Setup d={d} close={close} done={done} />); };

export function DrivePanel({ q, edit }: { q: Query<Drive>; edit: boolean }) {
  return (
    <Panel title="Google Drive"><Load q={q} rows={1}>{(d) => (
      <SettingRow title={<Status tone={d.connected ? 'ok' : 'neutral'}>{d.connected ? d.email || 'Connected' : 'Not connected'}</Status>} hint={d.connected ? 'Choose “Copy to Google Drive” in a schedule to use it.' : 'Keep copies of your backups outside this server.'}>
        {edit && (d.connected ? <>
          <Button kind="text" onClick={async () => { const r = await POST('drive/test'); toast(`Google Drive works${r.limit ? `, ${fmtBytes(r.limit - (r.used ?? 0))} free` : ''}`); }}>Test</Button>
          <Button danger onClick={async () => { if (await confirm({ title: 'Disconnect Google Drive?', body: 'Schedules that copy to Drive fail until you connect again. Files already in Drive stay there.', action: 'Disconnect', danger: true })) { await DEL('drive'); toast('Google Drive is disconnected'); await q.reload(); } }}>Disconnect</Button>
        </> : <Button kind="tonal" onClick={() => openDriveSetup(d, q.reload)}>Connect</Button>)}
      </SettingRow>
    )}</Load></Panel>
  );
}

/** Show a template the way the server fills it in. */
export function folderExample(template: string, kind: string, name: string, host: string) {
  const d = new Date(), p = (n: number) => String(n).padStart(2, '0');
  const v: Record<string, string> = { host, type: kind === 'site' ? 'website' : kind, name: name || 'panel', year: String(d.getFullYear()), month: p(d.getMonth() + 1), day: p(d.getDate()), time: `${p(d.getHours())}-${p(d.getMinutes())}` };
  v.date = `${v.year}-${v.month}-${v.day}`;
  return template.replace(/\{(\w+)\}/g, (m, k) => v[k] ?? m).split('/').map((s) => s.trim()).filter(Boolean).join(' / ');
}
