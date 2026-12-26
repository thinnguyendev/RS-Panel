/** Overview of a sub account: what it has and what it may still create. */
import { can } from '../api';
import { useSession } from '../app';
import { fmtNum } from '../format';
import { Banner, Empty, Facts, Panel, Stats } from '../ui';

export default function MemberHome() {
  const { health, username } = useSession();
  const a = health.account!;
  const all = [
    { id: 'site', label: 'Websites', perm: 'sites.view', href: '#/sites' },
    { id: 'database', label: 'Databases', perm: 'db.view', href: '#/databases' },
    { id: 'app', label: 'Docker apps and containers', perm: 'docker.view', href: '#/docker' },
    { id: 'ftp', label: 'FTP accounts', perm: 'ftp.manage', href: '#/ftp' },
    { id: 'backup', label: 'Backups', perm: 'backups.view', href: '#/backups' },
  ].filter((x) => can(x.perm));
  return (
    <>
      {all.length ? <Stats items={all.map(({ id, label, href }) => {
        const n = a.usage[id] ?? 0, max = a.limits[id];
        return { label, href, value: fmtNum(n), sub: id === 'app' ? undefined : max === undefined ? 'No limit' : `of ${max}`, meter: max ? Math.min(100, (n / max) * 100) : undefined };
      })} /> : <Empty icon="lock" title="No permissions yet">Ask your administrator which parts of the panel you may use.</Empty>}
      <Panel title="Your account">
        <Facts items={[
          ['Username', username],
          health.public_ip ? ['Server address for DNS', <span className="mono">{health.public_ip}</span>] : null,
          ['Panel version', health.version],
        ]} />
        <Banner tone="info">{a.private
          ? 'This account is private. Administrators cannot open your websites, files, databases, backups or activity in the panel, but they can suspend or delete the account. Whoever has root access to the server itself can still reach its data.'
          : 'Administrators can see and manage everything in this account.'}</Banner>
      </Panel>
    </>
  );
}
