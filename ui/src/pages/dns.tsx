import { useState } from 'react';
import { GET, POST, qs, useApi } from '../api';
import { useQueryState } from '../router';
import { Banner, Button, Empty, FormDialog, FormGrid, Load, LogView, openDialog, Panel, Select, Table, Tabs, Tag, TextField, toast, useForm } from '../ui';

const TYPES = ['A', 'AAAA', 'CNAME', 'MX', 'NS', 'TXT', 'SOA', 'PTR', 'SRV', 'CAA'];

function Lookup() {
  const f = useForm({ name: '', type: 'A', server: '' });
  const [r, setR] = useState<{ look: any; prop: any } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <>
      <Panel pad>
        <form onSubmit={async (e) => {
          e.preventDefault();
          setBusy(true); setError(null);
          try {
            const name = f.v.name.trim();
            const [look, prop] = await Promise.all([GET(`dns/lookup?${qs({ name, type: f.v.type, server: f.v.server.trim() })}`), GET(`dns/propagate?${qs({ name, type: f.v.type })}`)]);
            setR({ look, prop });
          } catch (x) { setError((x as Error).message); } finally { setBusy(false); }
        }}>
          <FormGrid>
            <TextField label="Domain or host" mono required placeholder="example.com" {...f.bind('name')} />
            <Select label="Record type" {...f.bind('type')} options={TYPES} />
            <TextField label="Resolver (optional)" mono placeholder="1.1.1.1" {...f.bind('server')} />
            <div style={{ paddingBlockStart: 10 }}><Button type="submit" kind="filled" icon="search" busy={busy}>Look up</Button></div>
          </FormGrid>
        </form>
        {error && <Banner tone="bad">{error}</Banner>}
      </Panel>
      {r && (
        <div className="cols">
          <Panel title="Answer" meta={r.look.server && `from ${r.look.server}`}>
            <Table rows={r.look.records ?? []} id={(x: any) => `${x.type}${x.name}${x.value}`} empty={<Empty icon="search" title={`No ${r.look.type} record`} />} columns={[
              { head: 'Value', grow: true, cell: (x) => <span className="mono break" style={{ whiteSpace: 'normal' }}>{x.value}</span> },
              { head: 'Type', cell: (x) => <Tag>{x.type}</Tag> },
              { head: 'TTL', end: true, cell: (x) => x.ttl },
            ]} />
          </Panel>
          <Panel title="Propagation" meta="Public resolvers">
            <Table rows={r.prop.resolvers ?? []} id={(x: any) => x.ip} columns={[
              { head: 'Resolver', cell: (x) => x.resolver },
              { head: 'Answer', grow: true, cell: (x) => <span className="mono">{(x.values ?? []).join(', ') || x.error || 'no answer'}</span> },
              { head: '', cell: (x) => <Tag tone={x.ok && x.consistent ? 'ok' : 'warn'}>{!x.ok ? 'no answer' : x.consistent ? 'same' : 'differs'}</Tag> },
            ]} />
          </Panel>
        </div>
      )}
    </>
  );
}
function SiteChecks() {
  const q = useApi('dns/sites');
  return (
    <Panel title="DNS of your websites" meta="Address, mail and policy records" actions={<Button icon="refresh" onClick={q.reload}>Check again</Button>}>
      <Load q={q} rows={8}>{(d: any) => <Table rows={d.sites} id={(s: any) => s.domain} empty={<Empty icon="web" title="No websites yet" />} columns={[
        { head: 'Domain', cell: (s) => s.domain },
        ...((d.sites[0]?.checks ?? []) as any[]).map((c, i) => ({ head: c.label as string, cell: (s: any) => { const x = s.checks[i]; return x && <span title={x.value ?? ''}><Tag tone={x.ok ? 'ok' : 'warn'}>{x.ok ? 'found' : 'missing'}</Tag></span>; } })),
      ]} />}</Load>
    </Panel>
  );
}
function HostEntry({ close, done }: { close: () => void; done: () => Promise<void> }) {
  const f = useForm({ ip: '', names: '' });
  return (
    <FormDialog title="Add hosts entry" submit="Add entry" close={close} onSubmit={async () => { await POST('dns/hosts', { ip: f.v.ip.trim(), names: f.v.names.trim() }); toast('Entry added'); void done(); }}>
      <TextField label="IP address" mono required autoFocus placeholder="10.0.0.5" {...f.bind('ip')} />
      <TextField label="Host names" mono required placeholder="app.internal app" hint="Separate names with a space." {...f.bind('names')} />
    </FormDialog>
  );
}
function Hosts() {
  const q = useApi('dns/hosts');
  return (
    <Load q={q}>{(d: any) => (
      <div className="cols">
        <Panel title="Hosts file" meta={d.hosts_path} actions={<Button icon="add" onClick={() => { openDialog((close) => <HostEntry close={close} done={q.reload} />); }}>Add entry</Button>}>
          <Table rows={d.hosts} id={(h: any) => h.ip + h.names} columns={[{ head: 'Address', cell: (h) => <span className="mono">{h.ip}</span> }, { head: 'Names', grow: true, cell: (h) => <span className="mono">{h.names.join(' ')}</span> }]} />
        </Panel>
        <Panel title="Resolver" meta={(d.nameservers ?? []).join(', ')}><LogView plain text={d.resolv ?? ''} /></Panel>
      </div>
    )}</Load>
  );
}
export default function Dns() {
  const [tab, setTab] = useQueryState<'lookup' | 'sites' | 'hosts'>('tab', 'lookup');
  return (
    <>
      <Tabs value={tab} onChange={setTab} items={[{ id: 'lookup', label: 'Lookup' }, { id: 'sites', label: 'Website checks' }, { id: 'hosts', label: 'Hosts and resolver' }]} />
      {tab === 'lookup' ? <Lookup /> : tab === 'sites' ? <SiteChecks /> : <Hosts />}
    </>
  );
}
