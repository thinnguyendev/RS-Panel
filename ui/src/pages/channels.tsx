import { useState } from 'react';
import { DEL, enc, POST, PUT, useApi } from '../api';
import { Banner, Button, Checkbox, confirm, Empty, FormDialog, FormGrid, Load, openDialog, Panel, Select, SettingRow, Status, Switch, Table, Tag, TextField, toast, Two, useForm, type IconName } from '../ui';
import { InstallButton } from '../ui/apps';

interface Channel { id: string; kind: string; name: string; on: boolean; critical: boolean; signins: boolean; config: Record<string, string>; set: string[] }
export interface Mailer { mode: string; host: string; port: number; security: string; user: string; from: string; password_set: boolean; local: boolean; ready: boolean }

interface Field { key: string; label: string; secret?: boolean; optional?: boolean; hint?: string; placeholder?: string }
const URL_FIELD = (placeholder: string, hint?: string): Field => ({ key: 'url', label: 'Webhook address', secret: true, placeholder, hint });
/** Every service: its name, how to get the values, and which ones it needs. */
export const KINDS: Record<string, { name: string; icon: IconName; help: string; fields: Field[] }> = {
  email: { name: 'Email', icon: 'mail', help: 'Sent with the mail account set below.', fields: [{ key: 'to', label: 'Send to', placeholder: 'ops@example.com', hint: 'Separate several addresses with commas.' }] },
  telegram: { name: 'Telegram', icon: 'send', help: 'Talk to @BotFather, send /newbot and copy the token. Then write any message to your new bot, or add it to a group, and press “Find chat”.', fields: [
    { key: 'token', label: 'Bot token', secret: true, placeholder: '123456:ABC…' }, { key: 'chat', label: 'Chat ID', placeholder: '-1001234567890' }, { key: 'topic', label: 'Topic (optional)', optional: true, hint: 'Only for groups with topics.' }] },
  discord: { name: 'Discord', icon: 'forum', help: 'In Discord open Server settings, Integrations, Webhooks, and make a webhook for the channel.', fields: [URL_FIELD('https://discord.com/api/webhooks/…')] },
  slack: { name: 'Slack', icon: 'forum', help: 'Make an app at api.slack.com/apps, turn on Incoming Webhooks and add one to the channel.', fields: [URL_FIELD('https://hooks.slack.com/services/…')] },
  lark: { name: 'Lark / Feishu', icon: 'forum', help: 'In the group open Settings, Bots, and add a Custom Bot. If you turn on its signature check, copy the secret as well.', fields: [URL_FIELD('https://open.larksuite.com/open-apis/bot/v2/hook/…'), { key: 'secret', label: 'Signing secret (optional)', secret: true, optional: true }] },
  teams: { name: 'Microsoft Teams', icon: 'group', help: 'In the channel open Workflows and choose “Send webhook alerts to a channel”.', fields: [URL_FIELD('https://…')] },
  googlechat: { name: 'Google Chat', icon: 'forum', help: 'In the space open Apps & integrations, Webhooks.', fields: [URL_FIELD('https://chat.googleapis.com/v1/spaces/…')] },
  mattermost: { name: 'Mattermost / Rocket.Chat', icon: 'forum', help: 'Make an incoming webhook under Integrations.', fields: [URL_FIELD('https://chat.example.com/hooks/…')] },
  ntfy: { name: 'ntfy', icon: 'notifications', help: 'Choose a topic name that is hard to guess, and subscribe to it in the ntfy app.', fields: [{ key: 'url', label: 'Topic address', placeholder: 'https://ntfy.sh/my-secret-topic' }, { key: 'token', label: 'Access token (optional)', secret: true, optional: true }] },
  gotify: { name: 'Gotify', icon: 'notifications', help: 'Make an application in Gotify and copy its token.', fields: [{ key: 'url', label: 'Server address', placeholder: 'https://gotify.example.com' }, { key: 'token', label: 'Application token', secret: true }] },
  pushover: { name: 'Pushover', icon: 'notifications', help: 'Make an application at pushover.net. The user key is on its start page.', fields: [{ key: 'token', label: 'Application token', secret: true }, { key: 'user', label: 'User or group key', secret: true }] },
  webhook: { name: 'Webhook', icon: 'cable', help: 'Receives a JSON POST with severity, title, detail, host and time. Works with n8n, Zapier, Make and your own programs.', fields: [URL_FIELD('https://hooks.example.com/…'), { key: 'token', label: 'Bearer token (optional)', secret: true, optional: true }] },
};

function ChannelForm({ c, close, done }: { c?: Channel; close: () => void; done: () => Promise<void> }) {
  const [kind, setKind] = useState(c?.kind ?? 'telegram');
  const f = useForm({ name: c?.name ?? '', critical: c?.critical ?? false, signins: c?.signins ?? false, on: c?.on ?? true });
  const [config, setConfig] = useState<Record<string, string>>(c?.config ?? {});
  const [chats, setChats] = useState<{ id: string; name: string; topic: number | null }[] | null>(null);
  const k = KINDS[kind]!;
  return (
    <FormDialog title={c ? `Edit ${c.name}` : 'New channel'} submit="Save and test" close={close} onSubmit={async () => {
      const { id } = await POST('channels', { id: c?.id ?? '', kind, ...f.v, config });
      await done();
      try { await POST(`channels/${enc(id)}/test`); toast(`Test message sent to ${k.name}`); } catch (e) { toast(`Saved, but the test failed: ${(e as Error).message}`, 'error'); }
    }}>
      {!c && <Select label="Service" value={kind} onChange={(v) => { setKind(v); setConfig({}); setChats(null); }} options={Object.entries(KINDS).map(([id, x]): [string, string] => [id, x.name])} />}
      <p className="muted small">{k.help}</p>
      <FormGrid>
        {k.fields.map((x) => <TextField key={kind + x.key} label={x.label} mono wide={x.key === 'url' || x.key === 'token'} type={x.secret ? 'password' : 'text'} autoComplete={x.secret ? 'new-password' : 'off'}
          required={!x.optional && !c?.set.includes(x.key)} placeholder={c?.set.includes(x.key) ? 'Saved. Leave empty to keep it.' : x.placeholder} hint={x.hint} value={config[x.key] ?? ''} onChange={(v) => setConfig({ ...config, [x.key]: v })} />)}
      </FormGrid>
      {kind === 'telegram' && <div className="row wrap"><Button icon="search" onClick={async () => { const r = await POST('channels/chats', { id: c?.id ?? '', token: config.token ?? '' }); setChats(r.chats); }}>Find chat</Button>
        {chats?.map((x) => <Button key={x.id + x.topic} kind="tonal" onClick={() => setConfig({ ...config, chat: x.id, topic: x.topic ? String(x.topic) : '' })}>{x.name || x.id}{x.topic ? ` · topic ${x.topic}` : ''}</Button>)}
        {chats?.length === 0 && <span className="muted small">No messages yet. Write to the bot first, then try again.</span>}</div>}
      <TextField label="Name (optional)" maxLength={60} placeholder={k.name} {...f.bind('name')} />
      <div><Checkbox label="Only critical alerts" {...f.check('critical')} /><br /><Checkbox label="Also tell when somebody signs in to the panel" {...f.check('signins')} /></div>
    </FormDialog>
  );
}

export function MailerForm({ m, close, done }: { m: Mailer; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ mode: m.mode, host: m.host, port: String(m.port || 465), security: m.security || 'tls', user: m.user, password: '', from: m.from, to: '' });
  const smtp = f.v.mode === 'smtp';
  return (
    <FormDialog title="Outgoing mail" submit={f.v.to.trim() ? 'Save and test' : 'Save'} close={close} onSubmit={async () => {
      const { to, port, ...v } = f.v;
      await PUT('mailer', { ...v, port: Number(port) || 0 });
      await done();
      if (to.trim()) await POST('mailer/test', { to: to.trim() });
      toast(to.trim() ? 'Saved, and a test message was sent' : 'Mail settings saved');
    }}>
      <Select label="Send with" {...f.bind('mode')} options={[['local', 'The mail server on this machine'], ['smtp', 'An SMTP account']]} />
      {!smtp && !m.local && <Banner tone="warn" action={<InstallButton id="mail" kind="text" />}>There is no mail server on this machine.</Banner>}
      {!smtp && <p className="muted small">Mail straight from a server often ends up in spam, and many providers block port 25. An SMTP account of your mail provider is more reliable.</p>}
      {smtp && <FormGrid>
        <TextField label="SMTP server" mono required placeholder="smtp.example.com" {...f.bind('host')} />
        <Select label="Encryption" value={f.v.security} onChange={(v) => { f.set({ security: v, port: v === 'tls' ? '465' : v === 'starttls' ? '587' : '25' }); }} options={[['tls', 'TLS (usually port 465)'], ['starttls', 'STARTTLS (usually port 587)'], ['none', 'None (only on this machine)']]} />
        <TextField label="Port" type="number" min={1} max={65535} required {...f.bind('port')} />
        <TextField label="User name" mono placeholder="alerts@example.com" {...f.bind('user')} />
        <TextField label="Password" type="password" autoComplete="new-password" placeholder={m.password_set ? 'Saved. Leave empty to keep it.' : ''} hint="Gmail and others need an app password here." {...f.bind('password')} />
      </FormGrid>}
      <TextField label={smtp ? 'Sender address' : 'Sender address (optional)'} type="email" placeholder={smtp ? 'Same as the user name' : `root@${location.hostname}`} {...f.bind('from')} />
      <TextField label="Send a test to (optional)" type="email" {...f.bind('to')} />
    </FormDialog>
  );
}

export function Channels() {
  const q = useApi<{ channels: Channel[]; mailer: Mailer }>('channels');
  const edit = (c?: Channel) => { openDialog((close) => <ChannelForm c={c} close={close} done={q.reload} />); };
  return (
    <Panel title="Channels" actions={<Button icon="add" onClick={() => edit()}>New channel</Button>}><Load q={q} rows={2}>{(d) => <>
      <Table rows={d.channels} id={(c) => c.id} onOpen={edit} empty={<Empty icon="notifications" title="No channels yet" action={<Button kind="tonal" onClick={() => edit()}>New channel</Button>}>Alerts only show in the panel. Add Telegram, Discord, Slack, Lark, email and others to be told right away.</Empty>} columns={[
        { head: 'Channel', grow: true, cell: (c) => <Two a={c.name} b={KINDS[c.kind]?.name ?? c.kind} /> },
        { head: 'Receives', cell: (c) => <span className="row wrap"><Tag>{c.critical ? 'critical alerts' : 'all alerts'}</Tag>{c.signins && <Tag>sign-ins</Tag>}</span> },
        { head: 'On', cell: (c) => <Switch hideLabel label={`${c.name} on`} checked={c.on} onChange={async (on) => { await POST('channels', { ...c, on }); await q.reload(); }} /> },
      ]} actions={(c) => [
        { label: 'Send test', icon: 'send', main: true, onClick: async () => { await POST(`channels/${enc(c.id)}/test`); toast('Test message sent'); } },
        { label: 'Edit', icon: 'edit', onClick: () => edit(c) },
        { label: 'Delete', icon: 'delete', danger: true, onClick: async () => { if (await confirm({ title: `Delete ${c.name}?`, action: 'Delete', danger: true })) { await DEL(`channels/${enc(c.id)}`); await q.reload(); } } },
      ]} />
      <SettingRow title={<span className="row">Outgoing mail<Status tone={d.mailer.ready ? 'ok' : 'warn'}>{d.mailer.ready ? 'Ready' : 'Not set up'}</Status></span>} hint={`${d.mailer.mode === 'smtp' ? `Through ${d.mailer.host}` : d.mailer.local ? 'Through the mail server on this machine' : 'Enter an SMTP account or install a mail server'}. Used for alerts and sign-in codes.`}>
        <Button onClick={() => { openDialog((close) => <MailerForm m={d.mailer} close={close} done={q.reload} />); }}>{d.mailer.ready ? 'Change' : 'Set up'}</Button>
      </SettingRow>
    </>}</Load></Panel>
  );
}
