import { DEL, enc, isMember, POST, useApi } from '../api';
import { plural } from '../format';
import { Button, confirm, Empty, FormDialog, Load, openDialog, Panel, Select, Table, TextField, toast, useForm } from '../ui';
import { handBack, randomPassword } from '../ui/shared';

function Account({ login, close, done }: { login?: string; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ login: login ?? '', password: randomPassword(16), home: '' });
  // A sub account's logins open one of its own websites.
  const sites = useApi<{ sites: any[] }>(isMember() && !login ? 'sites' : null);
  const roots: string[] = (sites.data?.sites ?? []).filter((s) => s.kind === 'static' || s.kind === 'php').map((s) => s.root);
  const home = isMember() ? f.v.home || roots[0] || '' : f.v.home.trim();
  return (
    <FormDialog size="small" title={login ? `New password for ${login}` : 'New FTP account'} submit={login ? 'Change password' : 'Create account'} close={close} onSubmit={async () => {
      if (login) await POST(`ftp/${enc(login)}/password`, { password: f.v.password });
      else await POST('ftp', { login: f.v.login.trim(), password: f.v.password, home });
      toast(login ? 'Password changed' : 'Account created');
      void done();
    }}>
      {!login && <TextField label="Login" mono required autoFocus {...f.bind('login')} />}
      <TextField label="Password" type="password" mono required hint="Generated for you. Show it to copy it." {...f.bind('password')} />
      {!login && isMember() && <Select label="Website" value={home} onChange={(v) => f.set({ home: v })} options={roots.length ? roots : [['', 'Create a website first']]} />}
      {!login && !isMember() && <TextField label="Home folder" mono required placeholder="/www/wwwroot/example.com" {...f.bind('home')} />}
    </FormDialog>
  );
}
export default function Ftp() {
  const q = useApi<{ accounts: any[] }>('ftp');
  const add = () => { openDialog((close) => <Account close={close} done={q.reload} />); };
  return (
    <Panel title="FTP accounts" meta={q.data && plural(q.data.accounts.length, 'account')} actions={<Button icon="add" kind="filled" onClick={add}>New account</Button>}>
      <Load q={q}>{(d) => <Table rows={d.accounts} id={(a) => a.login} empty={<Empty icon="swap_horiz" title="No FTP accounts" />} columns={[
        { head: 'Login', cell: (a) => a.login }, { head: 'Home folder', grow: true, cell: (a) => <span className="mono">{a.home}</span> },
      ]} actions={(a) => [
        { label: 'Change password', icon: 'key', main: true, onClick: () => { openDialog((close) => <Account login={a.login} close={close} done={q.reload} />); } },
        handBack('ftp', a.login, q.reload),
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete FTP account ${a.login}?`, body: 'Its files are kept.', action: 'Delete', danger: true })) { await DEL(`ftp/${enc(a.login)}`); toast('Account deleted'); await q.reload(); } } },
      ]} />}</Load>
    </Panel>
  );
}
