import { DEL, POST, useApi } from '../api';
import { plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Select, Switch, Table, Tag, TextField, toast, useForm } from '../ui';

const PRESETS: [string, string][] = [['', 'Custom'], ['22/tcp', 'SSH (22)'], ['80/tcp', 'HTTP (80)'], ['443/tcp', 'HTTPS (443)'], ['3306/tcp', 'MySQL (3306)'], ['5432/tcp', 'PostgreSQL (5432)'], ['6379/tcp', 'Redis (6379)']];
function Rule({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ port: '', protocol: 'tcp', action: 'allow', from: '', comment: '' });
  const preset = `${f.v.port}/${f.v.protocol}`;
  const exposed = f.v.action === 'allow' && !f.v.from.trim() && ['3306', '5432', '6379', '27017', '11211'].includes(f.v.port.trim());
  return (
    <FormDialog title="New firewall rule" submit="Add rule" close={close} onSubmit={async () => { await POST('firewall/rules', { port: f.v.port.trim(), protocol: f.v.protocol, action: f.v.action, from: f.v.from.trim(), comment: f.v.comment.trim() }); toast('Rule added'); void done(); }}>
      <FormGrid>
        <Select label="Service" value={PRESETS.some(([p]) => p === preset) ? preset : ''} onChange={(v) => { const [port, protocol] = v.split('/'); if (port) f.set({ port, protocol }); }} options={PRESETS} />
        <TextField label="Port or range" mono required placeholder="8080 or 6000:6100" {...f.bind('port')} />
        <Select label="Protocol" {...f.bind('protocol')} options={[['tcp', 'TCP'], ['udp', 'UDP'], ['', 'TCP and UDP']]} />
        <Select label="Action" {...f.bind('action')} options={[['allow', 'Allow'], ['deny', 'Deny (drop silently)'], ['reject', 'Reject'], ['limit', 'Limit repeated connections']]} />
        <TextField label="From" mono placeholder="Anywhere" hint="An address or network, for example 203.0.113.0/24." {...f.bind('from')} />
        <TextField label="Note (optional)" {...f.bind('comment')} />
      </FormGrid>
      {exposed && <Banner tone="warn">This opens a database to the whole internet. Enter the address that needs it under From.</Banner>}
    </FormDialog>
  );
}
export default function Firewall() {
  const q = useApi('firewall');
  const [find, setFind] = useQueryState('q', '');
  return (
    <Load q={q}>{(d: any) => !d.available ? <Empty icon="shield" title="UFW is not available">Install the ufw package to manage the firewall here.</Empty> : (
      <>
        {!d.active && <Banner tone="bad">The firewall is off. Every listening port is reachable from the internet.</Banner>}
        <Panel title="Rules" meta={plural(d.rules.length, 'rule')} actions={<>
          <Switch label={d.active ? 'Firewall on' : 'Firewall off'} checked={d.active} onChange={async (enabled) => {
            const ssh = d.rules.some((r: any) => /^(22|OpenSSH|ssh)\b/i.test(r.to) && /ALLOW|LIMIT/.test(r.action));
            if (!(await confirm(enabled ? { title: 'Turn on the firewall?', body: ssh ? 'Only ports with an allow rule stay reachable.' : 'There is no rule that allows SSH on port 22. You could lose remote access.', action: 'Turn on', danger: !ssh } : { title: 'Turn off the firewall?', body: 'All port filtering stops.', action: 'Turn off', danger: true }))) return;
            await POST('firewall/toggle', { enabled });
            await q.reload();
          }} />
          <Search value={find} onChange={setFind} />
          <Button icon="add" kind="filled" onClick={() => { openDialog((close) => <Rule close={close} done={q.reload} />); }}>New rule</Button>
        </>}>
          <Table rows={d.rules as any[]} id={(r) => r.number} filter={[find, (r) => `${r.to} ${r.from} ${r.comment} ${r.action}`]} empty={<Empty icon="shield" title="No rules" />} columns={[
            { head: 'Port', sort: (r) => r.to, cell: (r) => <span className="mono">{r.to}</span> },
            { head: 'Action', sort: (r) => r.action, cell: (r) => <Tag tone={/ALLOW/.test(r.action) ? 'ok' : /LIMIT/.test(r.action) ? 'info' : 'bad'}>{r.action.toLowerCase()}</Tag> },
            { head: 'From', sort: (r) => r.from, cell: (r) => <span className="mono">{r.from}</span> },
            { head: 'Note', grow: true, cell: (r) => r.comment },
            { head: '#', end: true, sort: (r) => r.number, wideOnly: true, cell: (r) => r.number },
          ]} actions={(r) => [{ label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this rule?', body: `${r.action} ${r.to} from ${r.from}. ${/^(22|OpenSSH|ssh)\b/i.test(r.to) ? 'This may cut off your SSH access.' : ''}`, action: 'Delete', danger: true })) { await DEL(`firewall/rules/${r.number}`); toast('Rule deleted'); await q.reload(); } } }]} />
        </Panel>
      </>
    )}</Load>
  );
}
