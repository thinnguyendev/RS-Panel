import { DEL, POST, PUT, useApi } from '../api';
import { fmtAgo, fmtShort, plural } from '../format';
import { Button, confirm, Dialog, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Search, Status, Switch, Table, Tag, TextField, toast, Two, useForm } from '../ui';
import { useQueryState } from '../router';

function DomainForm({ d, close, done }: { d?: any; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ host: d?.host ?? '', upstream: d?.upstream ?? '', tls: d?.tls ?? true, enabled: d?.enabled ?? true });
  return (
    <FormDialog title={d ? d.host : 'Add domain'} submit={d ? 'Save' : 'Add domain'} close={close} onSubmit={async () => {
      if (d) await PUT(`domains/${d.id}`, { upstream: f.v.upstream.trim(), tls: f.v.tls, enabled: f.v.enabled });
      else await POST('domains', { host: f.v.host.trim(), upstream: f.v.upstream.trim(), tls: f.v.tls });
      toast(d ? 'Domain saved' : 'Domain added');
      void done();
    }}>
      <FormGrid>
        {!d && <TextField label="Domain" mono required autoFocus placeholder="app.example.com" {...f.bind('host')} />}
        <TextField label="Upstream" mono required placeholder="127.0.0.1:3000" {...f.bind('upstream')} />
      </FormGrid>
      <Switch label="HTTPS with an automatic certificate" {...f.check('tls')} />
      {d && <Switch label="Enabled" {...f.check('enabled')} />}
    </FormDialog>
  );
}
function History({ d, close }: { d: any; close: () => void }) {
  const q = useApi(`domains/${d.id}/history`);
  return (
    <Dialog size="large" title={d.host} meta="Recent checks" close={close}><Load q={q}>{(r: any) => <Table rows={r.history} id={(h: any) => h.ts} columns={[
      { head: 'Time', cell: (h) => fmtShort(h.ts) },
      { head: 'HTTP', cell: (h) => <Tag tone={h.http_status && h.http_status < 500 ? 'ok' : 'bad'}>{h.http_status ?? 'no answer'}</Tag> },
      { head: 'Time taken', end: true, cell: (h) => h.http_ms != null && `${h.http_ms} ms` },
      { head: 'DNS', cell: (h) => <Tag tone={h.dns_ok ? 'ok' : 'warn'}>{h.dns_ok ? 'OK' : 'mismatch'}</Tag> },
      { head: 'Note', grow: true, cell: (h) => h.error },
    ]} />}</Load></Dialog>
  );
}
export default function Domains() {
  const q = useApi<{ domains: any[] }>('domains', 30_000);
  const [find, setFind] = useQueryState('q', '');
  const edit = (d?: any) => openDialog((close) => <DomainForm d={d} close={close} done={q.reload} />);
  const ok = (d: any) => d.check?.http_status && d.check.http_status < 500;
  return (
    <Panel title="Domains" meta={q.data && plural(q.data.domains.length, 'domain')} actions={<>
      <Search value={find} onChange={setFind} />
      <Button icon="sync" onClick={async () => { await POST('caddy/sync'); toast('Caddy reloaded'); }}>Sync Caddy</Button>
      <Button icon="add" kind="filled" onClick={() => edit()}>Add domain</Button>
    </>}>
      <Load q={q}>{(r) => <Table rows={r.domains} id={(d) => d.id} filter={[find, (d) => `${d.host} ${d.upstream}`]} onOpen={edit} empty={<Empty icon="globe" title="No domains yet" action={<Button kind="tonal" onClick={() => edit()}>Add domain</Button>}>Send a domain to an app running on this server.</Empty>} columns={[
        { head: 'Domain', sort: (d) => d.host, cell: (d) => <Two a={d.host} b={d.check?.error} /> },
        { head: 'Status', cell: (d) => (!d.enabled ? <Status>Off</Status> : !d.check ? <Status>Not checked</Status> : <Status tone={ok(d) ? 'ok' : 'bad'}>{d.check.http_status ? `HTTP ${d.check.http_status}` : 'Unreachable'}</Status>) },
        { head: 'Upstream', grow: true, cell: (d) => <span className="mono">{d.upstream}</span> },
        { head: 'DNS', cell: (d) => d.check && <Tag tone={d.check.dns_ok ? 'ok' : 'warn'}>{d.check.dns_ok ? 'OK' : 'Elsewhere'}</Tag> },
        { head: 'Certificate', cell: (d) => (d.check?.tls_days_left != null ? <Tag tone={d.check.tls_days_left < 14 ? 'warn' : 'ok'}>{d.check.tls_days_left} days</Tag> : d.tls ? <Tag>pending</Tag> : <Tag>HTTP only</Tag>) },
        { head: 'Checked', cell: (d) => d.check && fmtAgo(d.check.ts) },
      ]} actions={(d) => [
        { label: 'Check now', icon: 'network_check', main: true, onClick: async () => { await POST(`domains/${d.id}/check`); await q.reload(); } },
        { label: 'Edit', icon: 'edit', onClick: () => edit(d) },
        { label: 'History', icon: 'history', onClick: () => { openDialog((close) => <History d={d} close={close} />); } },
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete ${d.host}?`, body: 'Caddy stops serving this domain.', action: 'Delete', danger: true })) { await DEL(`domains/${d.id}`); toast('Domain deleted'); await q.reload(); } } },
      ]} />}</Load>
    </Panel>
  );
}
