import { DEL, enc, POST, PUT, useApi } from '../api';
import { useSession } from '../app';
import { fmtShort, plural } from '../format';
import { go } from '../router';
import { Banner, Button, confirm, FormDialog, Load, openDialog, Panel, Status, Table, Tag, TextField, toast, useForm } from '../ui';

function Form({ mode, user, close, done }: { mode: 'create' | 'rename' | 'password'; user?: string; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ username: mode === 'rename' ? user! : '', password: '', repeat: '' });
  const title = { create: 'New administrator', rename: `Rename ${user}`, password: `New password for ${user}` }[mode];
  return (
    <FormDialog size="small" title={title} submit={{ create: 'Create account', rename: 'Rename', password: 'Change password' }[mode]} close={close} onSubmit={async () => {
      if (mode !== 'rename' && f.v.password !== f.v.repeat) throw new Error('The two passwords do not match.');
      const username = f.v.username.trim();
      if (mode === 'create') await POST('users', { username, password: f.v.password });
      else if (mode === 'rename') await PUT(`users/${enc(user!)}`, { username: user, new_username: username });
      else await POST(`users/${enc(user!)}/password`, { password: f.v.password });
      toast({ create: 'Account created', rename: 'Account renamed', password: 'Password changed' }[mode]);
      void done();
    }}>
      {mode !== 'password' && <TextField label="Username" required autoFocus hint="3 to 32 letters, digits, dots, dashes or underscores." {...f.bind('username')} />}
      {mode !== 'rename' && <><TextField label="Password" type="password" autoComplete="new-password" required minLength={10} hint="At least 10 characters." {...f.bind('password')} /><TextField label="Repeat password" type="password" autoComplete="new-password" required {...f.bind('repeat')} /></>}
      {mode === 'create' && <Banner tone="info">Every panel account has full control of the server.</Banner>}
      {mode === 'password' && <Banner tone="info">This signs {user} out everywhere.</Banner>}
    </FormDialog>
  );
}
export default function Accounts() {
  const { username, refresh } = useSession();
  const q = useApi<{ users: any[] }>('users');
  const open = (mode: 'create' | 'rename' | 'password', user?: string) => () => { openDialog((close) => <Form mode={mode} user={user} close={close} done={async () => { await q.reload(); refresh(); }} />); };
  return (
    <Panel title="Panel accounts" meta={q.data && plural(q.data.users.length, 'account')} actions={<Button icon="add" kind="filled" onClick={open('create')}>New account</Button>}>
      <Load q={q}>{(d) => <Table rows={d.users} id={(u) => u.username} columns={[
        { head: 'Username', grow: true, cell: (u) => <span className="name">{u.username}{(u.current || u.username === username) && <Tag tone="info">you</Tag>}</span> },
        { head: 'Two-step sign-in', cell: (u) => <Status tone={u.totp_enabled ? 'ok' : 'warn'}>{u.totp_enabled ? 'On' : 'Off'}</Status> },
        { head: 'Created', cell: (u) => u.created_at && <span className="nowrap">{fmtShort(u.created_at)}</span> },
      ]} actions={(u) => { const me = u.current || u.username === username; return [
        { label: 'Rename', icon: 'edit', onClick: open('rename', u.username) },
        me ? { label: 'Password and two-step sign-in', icon: 'security', onClick: () => go('/settings') } : { label: 'Change password', icon: 'key', onClick: open('password', u.username) },
        !me && { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete ${u.username}?`, body: 'The account is signed out and can no longer use the panel.', action: 'Delete', danger: true })) { await DEL(`users/${enc(u.username)}`); toast('Account deleted'); await q.reload(); } } },
      ]; }} />}</Load>
    </Panel>
  );
}
