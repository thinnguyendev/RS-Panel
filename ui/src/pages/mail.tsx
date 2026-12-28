import { DEL, enc, POST, PUT, useApi } from '../api';
import { fmtBytes, fmtShort, plural } from '../format';
import { Button, confirm, Empty, Facts, FormDialog, Load, LogView, openDialog, Panel, Status, Table, TextField, toast, useForm } from '../ui';
import { NeedsApp } from '../ui/apps';

function Alias({ a, close, done }: { a?: any; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ name: a?.name ?? '', targets: (a?.targets ?? []).join(', ') });
  return <FormDialog size="small" title={a ? `Alias ${a.name}` : 'New alias'} submit="Save alias" close={close} onSubmit={async () => { await PUT('mail/aliases', { name: f.v.name.trim(), targets: f.v.targets.trim() }); toast('Alias saved'); void done(); }}><TextField label="Alias" mono required disabled={!!a} placeholder="postmaster" {...f.bind('name')} /><TextField label="Deliver to" mono required placeholder="admin@example.com" hint="Separate several addresses with commas." {...f.bind('targets')} /></FormDialog>;
}
function Hostname({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ hostname: '' });
  return <FormDialog size="small" title="Accept mail for a hostname" submit="Add hostname" close={close} onSubmit={async () => { await POST('mail/hostnames', { hostname: f.v.hostname.trim() }); toast('Hostname added'); void done(); }}><TextField label="Hostname" mono required autoFocus placeholder="mail.example.com" {...f.bind('hostname')} /></FormDialog>;
}
function TestMail({ close }: { close: () => void }) {
  const f = useForm({ to: '', subject: 'RS Panel test message' });
  return <FormDialog size="small" title="Send a test message" submit="Send" close={close} onSubmit={async () => { await POST('mail/test', { to: f.v.to.trim(), subject: f.v.subject.trim() }); toast('Handed to the mail server'); }}><TextField label="Recipient" type="email" required autoFocus {...f.bind('to')} /><TextField label="Subject" {...f.bind('subject')} /></FormDialog>;
}
export default function Mail() {
  const st = useApi('mail', 30_000);
  const queue = useApi('mail/queue', 30_000);
  const aliases = useApi('mail/aliases');
  const hosts = useApi('mail/hostnames');
  return (
    <Load q={st}>{(s: any) => !s.installed ? <NeedsApp id="mail" name="Postfix" icon="mail" title="No mail server installed">Delivers mail from this server and its websites. For alerts and sign-in codes alone, an SMTP account under Alerts is enough.</NeedsApp> : (
      <>
        <Panel title={<span className="row">{s.mta}<Status tone={s.active ? 'ok' : 'bad'}>{s.active ? 'Running' : 'Stopped'}</Status></span>} actions={<>
          <Button icon="send" onClick={() => { openDialog((close) => <TestMail close={close} />); }}>Send test</Button>
          <Button icon="refresh" onClick={async () => { await POST('mail/reload'); toast('Configuration reloaded'); await st.reload(); }}>Reload</Button>
          <Button kind="text" danger={s.active} onClick={async () => { if (s.active && !(await confirm({ title: 'Stop the mail server?', body: 'Mail from this server waits until it is started again.', action: 'Stop', danger: true }))) return; await POST('mail/toggle', { enable: !s.active }); await st.reload(); }}>{s.active ? 'Stop' : 'Start'}</Button>
        </>}><Facts items={[['Hostname', s.hostname], ['Starts at boot', s.enabled ? 'Yes' : 'No'], ['Local SMTP (port 25)', s.smtp_local ? 'Listening' : 'Not listening'], ['Waiting in queue', plural(s.queue_len ?? 0, 'message')]]} /></Panel>
        <Panel title="Queue" actions={<Button icon="send" onClick={async () => { await POST('mail/flush'); toast('Delivery retried'); await queue.reload(); }}>Retry delivery</Button>}><Load q={queue} rows={2}>{(d: any) => <Table rows={d.queue ?? []} id={(m: any) => m.id} empty={<Empty icon="check_circle" title="The queue is empty" />} columns={[
          { head: 'Recipients', grow: true, cell: (m: any) => (m.recipients ?? []).join(', ') || '—' }, { head: 'Sender', cell: (m: any) => m.sender || '—' }, { head: 'ID', cell: (m: any) => <span className="mono">{String(m.id).slice(0, 16)}</span> }, { head: 'Size', end: true, cell: (m: any) => (m.size ? fmtBytes(m.size) : '') }, { head: 'Time', cell: (m: any) => m.modified && fmtShort(m.modified) },
        ]} />}</Load></Panel>
        <div className="cols">
          <Panel title="Aliases" meta={aliases.data?.path} actions={<Button icon="add" onClick={() => { openDialog((close) => <Alias close={close} done={aliases.reload} />); }}>New alias</Button>}><Load q={aliases}>{(d: any) => <Table rows={d.aliases ?? []} id={(a: any) => a.name} empty={<Empty icon="mail" title="No aliases">Forward local mail such as root to a real mailbox.</Empty>} columns={[{ head: 'Alias', cell: (a: any) => a.name }, { head: 'Delivers to', grow: true, cell: (a: any) => (a.targets ?? []).join(', ') }]} actions={(a: any) => [
            { label: 'Edit', icon: 'edit', main: true, onClick: () => { openDialog((close) => <Alias a={a} close={close} done={aliases.reload} />); } },
            { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete alias ${a.name}?`, action: 'Delete', danger: true })) { await DEL(`mail/aliases/${enc(a.name)}`); await aliases.reload(); } } },
          ]} />}</Load></Panel>
          <Panel title="Accepted hostnames" actions={<Button icon="add" onClick={() => { openDialog((close) => <Hostname close={close} done={hosts.reload} />); }}>Add</Button>}><Load q={hosts}>{(d: any) => <Table rows={(d.hostnames ?? []) as string[]} id={(h) => h} empty={<Empty icon="globe" title="Only the server's own hostname" />} columns={[{ head: 'Hostname', grow: true, cell: (h) => <span className="mono">{h}</span> }]} actions={(h) => [{ label: 'Remove', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Stop accepting mail for ${h}?`, action: 'Remove', danger: true })) { await DEL(`mail/hostnames/${enc(h)}`); await hosts.reload(); } } }]} />}</Load></Panel>
        </div>
        <Panel title="Mail log"><LogView text={s.log_tail ?? []} /></Panel>
      </>
    )}</Load>
  );
}
