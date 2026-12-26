import { DEL, enc, POST, PUT, useApi } from '../api';
import { plural } from '../format';
import { useQueryState } from '../router';
import { Banner, Button, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Select, Status, Switch, Table, Tabs, Tag, TextField, toast, useForm } from '../ui';

const TYPES = ['A', 'AAAA', 'CNAME', 'TXT', 'MX', 'NS', 'CAA', 'SRV', 'PTR'];

function RecordForm({ zone, r, close, done }: { zone: any; r?: any; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ type: r?.type ?? 'A', name: r?.name ?? '', content: r?.content ?? '', ttl: String(r?.ttl ?? 1), priority: String(r?.priority ?? ''), proxied: !!r?.proxied });
  const proxy = ['A', 'AAAA', 'CNAME'].includes(f.v.type);
  return (
    <FormDialog title={r ? 'Edit record' : `Add record to ${zone.name}`} submit={r ? 'Save' : 'Add record'} close={close} onSubmit={async () => {
      const body = { zone_id: zone.id, zone_name: zone.name, type: f.v.type, name: f.v.name.trim(), content: f.v.content.trim(), ttl: Number(f.v.ttl) || 1, proxied: proxy && f.v.proxied, priority: f.v.priority === '' ? null : Number(f.v.priority), comment: r?.comment ?? '' };
      if (r) await PUT(`cloudflare/records/${enc(zone.id)}/${enc(r.id)}`, body); else await POST('cloudflare/records', body);
      toast(r ? 'Record saved' : 'Record added');
      void done();
    }}>
      <FormGrid>
        <Select label="Type" {...f.bind('type')} options={TYPES} />
        <TextField label="Name" mono required placeholder={`www.${zone.name}`} {...f.bind('name')} />
        <TextField label="Content" mono required wide {...f.bind('content')} />
        <Select label="TTL" {...f.bind('ttl')} options={[['1', 'Automatic'], ['60', '1 minute'], ['300', '5 minutes'], ['3600', '1 hour'], ['86400', '1 day'], ...(['1', '60', '300', '3600', '86400'].includes(f.v.ttl) ? [] : [[f.v.ttl, `${f.v.ttl} seconds`] as [string, string]])]} />
        {['MX', 'SRV'].includes(f.v.type) && <TextField label="Priority" type="number" min={0} {...f.bind('priority')} />}
      </FormGrid>
      {proxy && <Switch label="Proxy through Cloudflare" {...f.check('proxied')} />}
    </FormDialog>
  );
}
function Records({ zone }: { zone: any }) {
  const q = useApi<{ records: any[] }>(`cloudflare/records?zone=${enc(zone.id)}`);
  const [find, setFind] = useQueryState('q', '');
  const edit = (r?: any) => openDialog((close) => <RecordForm zone={zone} r={r} close={close} done={q.reload} />);
  return (
    <Panel title={zone.name} meta={q.data && plural(q.data.records.length, 'record')} actions={<><Search value={find} onChange={setFind} /><Button icon="add" kind="filled" onClick={() => edit()}>Add record</Button></>}>
      <Load q={q}>{(d) => <Table rows={d.records} id={(r) => r.id} sort={[0, 1]} filter={[find, (r) => `${r.name} ${r.type} ${r.content}`]} onOpen={edit} empty={<Empty icon="dns" title="No records in this zone" />} columns={[
        { head: 'Name', sort: (r) => r.name, cell: (r) => r.name },
        { head: 'Type', sort: (r) => r.type, cell: (r) => <Tag>{r.type}</Tag> },
        { head: 'Content', grow: true, cell: (r) => <span className="mono">{r.content}</span> },
        { head: 'TTL', end: true, cell: (r) => (r.ttl === 1 ? 'auto' : r.ttl) },
        { head: 'Proxy', cell: (r) => (r.proxied ? <Tag tone="warn">proxied</Tag> : <Tag>DNS only</Tag>) },
      ]} actions={(r) => [
        { label: 'Edit', icon: 'edit', main: true, onClick: () => edit(r) },
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: 'Delete this record?', body: `${r.type} ${r.name} → ${r.content}`, action: 'Delete', danger: true })) { await DEL(`cloudflare/records/${enc(zone.id)}/${enc(r.id)}`); toast('Record deleted'); await q.reload(); } } },
      ]} />}</Load>
    </Panel>
  );
}
function Pointing() {
  const q = useApi<{ sites: any[] }>('cloudflare/sites');
  return (
    <Panel title="Websites on this server">
      <Load q={q}>{(d) => <Table rows={d.sites} id={(s) => s.site} empty={<Empty icon="web" title="No websites yet" />} columns={[
        { head: 'Website', cell: (s) => s.site },
        { head: 'Zone', grow: true, cell: (s) => s.zone ?? '—' },
        { head: 'Points here', cell: (s) => (s.zone ? <Status tone={s.match ? 'ok' : 'warn'}>{s.match ? 'Yes' : 'No'}</Status> : <Status>Not in Cloudflare</Status>) },
        { head: 'Server IP', cell: (s) => <span className="mono">{s.public_ip ?? '—'}</span> },
      ]} actions={(s) => [s.zone && !s.match && { label: 'Point to this server', icon: 'check', main: true, onClick: async () => { if (await confirm({ title: `Point ${s.site} here?`, body: 'Its A record in Cloudflare is created or changed to this server\'s public IP.', action: 'Update record' })) { const r = await POST('cloudflare/site/ensure', { domain: s.site }); toast(`${r.name} now points to ${r.content}`); await q.reload(); } } }]} />}</Load>
    </Panel>
  );
}
function Main({ st, reload }: { st: any; reload: () => Promise<void> }) {
  const zones = useApi<{ zones: any[] }>('cloudflare/zones');
  const [tab, setTab] = useQueryState('zone', '');
  const list = zones.data?.zones ?? [];
  const zone = list.find((z) => z.name === tab) ?? (tab === 'sites' ? null : list[0]);
  return (
    <Load q={zones}>{() => (
      <>
        <Tabs value={zone?.name ?? 'sites'} onChange={setTab} items={[...list.map((z) => ({ id: z.name as string, label: z.name as string })), { id: 'sites', label: 'Website check' }]} actions={<>
          <span className="muted small">Token {st.token_hint}</span>
          <Button kind="text" danger onClick={async () => { if (await confirm({ title: 'Disconnect Cloudflare?', body: 'The saved API token is removed. DNS records are not changed.', action: 'Disconnect', danger: true })) { await DEL('cloudflare'); toast('Disconnected'); await reload(); } }}>Disconnect</Button>
        </>} />
        {zone ? <Records key={zone.id} zone={zone} /> : <Pointing />}
      </>
    )}</Load>
  );
}
export default function Cloudflare() {
  const q = useApi('cloudflare');
  const f = useForm({ token: '' });
  return (
    <Load q={q}>{(st: any) => (st.configured && st.verified ? <Main st={st} reload={q.reload} /> : (
      <div className="narrow"><Panel title="Connect Cloudflare" pad>
        {st.configured && <Banner tone="bad">{st.error || 'Cloudflare no longer accepts the saved token.'}</Banner>}
        <p className="muted">Create a token in Cloudflare under My Profile → API Tokens with “Zone → Zone → Read” and “Zone → DNS → Edit”. It is verified before it is saved.</p>
        <TextField label="API token" type="password" mono {...f.bind('token')} />
        <div className="row"><Button kind="filled" disabled={!f.v.token.trim()} onClick={async () => { await POST('cloudflare/token', { token: f.v.token.trim() }); toast('Cloudflare connected'); await q.reload(); }}>Verify and save</Button></div>
      </Panel></div>
    ))}</Load>
  );
}
