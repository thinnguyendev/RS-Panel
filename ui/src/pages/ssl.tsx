import { GET, POST, useApi } from '../api';
import { fmtTime } from '../format';
import { go } from '../router';
import { Banner, Button, Dialog, Empty, Load, LogView, openDialog, Panel, Table, Tag, Two } from '../ui';
import { InstallButton } from '../ui/apps';
import { CertTag, type Site } from './sites';
import { chooseCert, issueCert } from './site';
import { CERT_KIND } from '../ui/certs';

export default function Ssl() {
  const q = useApi<{ sites: Site[]; acme: any[]; acme_installed: boolean }>('ssl');
  return (
    <>
      <Panel title="Website certificates" actions={<Button icon="refresh" onClick={async () => {
        const r = await POST('ssl/renew');
        openDialog((close) => <Dialog title="Renewal check" size="large" close={close}><LogView text={String(r.output ?? r.message ?? 'Finished')} /></Dialog>);
        await q.reload();
      }}>Renew due</Button>}>
        <Load q={q}>{(d) => (
          <Table rows={d.sites} id={(s) => s.name} sort={[1, 1]} onOpen={(s) => go(`/site/${encodeURIComponent(s.name)}`, { tab: 'ssl' })} empty={<Empty icon="verified_user" title="No websites yet" />}
            columns={[
              { head: 'Domain', sort: (s) => s.name, cell: (s) => <Two a={s.name} b={(s as any).failed ? <span title={(s as any).failed.error}>Last try failed: {(s as any).failed.error}</span> : s.status?.cert_error} /> },
              { head: 'Valid for', sort: (s) => (s.ssl ? s.status?.cert?.days_left ?? -1 : 1e6), cell: (s) => <CertTag site={s} /> },
              { head: 'Source', cell: (s) => (s.ssl ? CERT_KIND[s.status?.cert_kind ?? 'none'] : '') },
              { head: 'Issuer', grow: true, cell: (s) => (s.status?.cert?.self_signed ? '' : s.status?.cert?.issuer) },
              { head: 'Expires', cell: (s) => s.status?.cert && fmtTime(s.status.cert.expires) },
            ]}
            actions={(s) => [
              ['acme', 'waiting'].includes(s.status?.cert_kind ?? '') && { label: s.status?.cert_kind === 'acme' ? 'Reissue' : 'Try now', icon: 'refresh', onClick: () => issueCert(s.name, q.reload).finally(() => void q.reload()) },
              { label: 'Change certificate', icon: 'verified_user', onClick: () => chooseCert(s, q.reload) },
            ]} />
        )}</Load>
      </Panel>
      {q.data && !q.data.acme_installed && <Banner tone="warn" action={<InstallButton id="acme" kind="text" />}>acme.sh is not installed, so certificates cannot be issued or renewed.</Banner>}
      <Panel title="acme.sh registry" meta="Certificates that renew automatically">
        <Load q={q}>{(d) => <Table rows={d.acme} id={(a) => a.domain + a.key_length} empty={<Empty title="No entries">Issued certificates appear here and renew on their own.</Empty>} columns={[
          { head: 'Domain', grow: true, cell: (a) => a.domain },
          { head: 'Key', cell: (a) => <Tag>{String(a.key_length).replace(/"/g, '') || '—'}</Tag> },
          { head: 'Authority', cell: (a) => a.ca },
          { head: 'Issued', cell: (a) => fmtTime(a.created) },
          { head: 'Renews', cell: (a) => fmtTime(a.renew) },
        ]} />}</Load>
      </Panel>
      <NginxCheck />
    </>
  );
}
function NginxCheck() {
  const q = useApi('nginx/status');
  return q.data && !q.data.test_ok ? <Banner tone="bad" action={<Button kind="text" onClick={() => GET('nginx/status').then(q.reload)}>Test again</Button>}>Nginx configuration test failed: {q.data.test_output}</Banner> : null;
}
