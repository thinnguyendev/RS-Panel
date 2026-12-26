/** Settings > Sign-in protection: limits, captcha and blocked addresses. */
import { useState } from 'react';
import { DEL, PUT, useApi, type Query } from '../api';
import { Banner, Button, FormDialog, FormGrid, IconButton, Load, openDialog, Panel, Select, SettingRow, Status, TextField, toast, useForm } from '../ui';
import { FrameCaptcha, PROVIDER_NAME, type Provider } from '../ui/captcha';

interface Policy { max_failures: number; window_minutes: number; block_minutes: number; requests_per_minute: number; captcha: Provider; captcha_after: number; site_key: string; secret: string; has_secret: boolean }
interface Data { under_attack: boolean; policy: Policy; blocked: { address: string; minutes: number }[]; your_address: string }

const time = (m: number) => (m % 1440 === 0 ? `${m / 1440} d` : m % 60 === 0 ? `${m / 60} h` : `${m} min`);
const KEYS_PAGE: Partial<Record<Provider, string>> = { recaptcha: 'https://www.google.com/recaptcha/admin', hcaptcha: 'https://dashboard.hcaptcha.com' };

function Limits({ p, close, done }: { p: Policy; close: () => void; done: () => void }) {
  const f = useForm({ max_failures: p.max_failures, window_minutes: p.window_minutes, block_minutes: p.block_minutes, requests_per_minute: p.requests_per_minute });
  const num = (k: keyof typeof f.v, min: number, max: number) => ({ type: 'number', inputMode: 'numeric' as const, required: true, min, max, ...f.bind(k) });
  return (
    <FormDialog title="Sign-in limits" submit="Save" close={close} onSubmit={async () => {
      await PUT('signin-protection', { policy: { ...p, ...Object.fromEntries(Object.entries(f.v).map(([k, v]) => [k, Number(v)])) } });
      toast('Limits saved');
      done();
    }}>
      <FormGrid>
        <TextField label="Failed sign-ins allowed" {...num('max_failures', 3, 100)} />
        <TextField label="Counted over (minutes)" {...num('window_minutes', 1, 1440)} />
        <TextField label="Block for (minutes)" {...num('block_minutes', 1, 10080)} />
        <TextField label="Requests per minute" hint="For signed-in addresses, at least 120. 0 turns this limit off." {...num('requests_per_minute', 0, 100000)} />
      </FormGrid>
    </FormDialog>
  );
}

function Captcha({ p, close, done }: { p: Policy; close: () => void; done: () => void }) {
  const f = useForm({ captcha: p.captcha, after: String(p.captcha_after), site_key: p.site_key, secret: '' });
  const [token, setToken] = useState('');
  const [tested, setTested] = useState('');
  const kind = f.v.captcha as Provider;
  const external = kind === 'recaptcha' || kind === 'hcaptcha';
  const siteKey = f.v.site_key.trim();
  const changed = external && (kind !== p.captcha || siteKey !== p.site_key || !!f.v.secret);
  const choices: [string, string][] = [['0', 'Every time']];
  for (let n = 1; n < Math.min(p.max_failures, 6); n++) choices.push([String(n), `After ${n} failed ${n === 1 ? 'attempt' : 'attempts'}`]);
  if (!choices.some(([v]) => v === f.v.after)) choices.push([f.v.after, `After ${f.v.after} failed attempts`]);
  const reset = () => { setToken(''); setTested(''); };
  return (
    <FormDialog title="Captcha at sign-in" submit="Save" close={close} disabled={changed && !token} onSubmit={async () => {
      try {
        await PUT('signin-protection', { policy: { ...p, captcha: kind, captcha_after: Number(f.v.after), site_key: siteKey, secret: f.v.secret.trim() }, captcha_token: token || undefined });
      } catch (e) { reset(); throw e; }
      toast(kind === 'off' ? 'Captcha is off' : 'Captcha saved');
      done();
    }}>
      <FormGrid>
        <Select label="Captcha" value={kind} options={(Object.keys(PROVIDER_NAME) as Provider[]).map((k): [string, string] => [k, PROVIDER_NAME[k]])} onChange={(v) => { f.set({ captcha: v as Provider, site_key: v === p.captcha ? p.site_key : '', secret: '' }); reset(); }} />
        {kind !== 'off' && <Select label="Show it" options={choices} {...f.bind('after')} />}
      </FormGrid>
      {kind === 'simple' && <p className="muted">The panel draws the picture itself, so nothing is sent to other companies. It stops simple bots, not determined ones.</p>}
      {external && <>
        <p className="muted">Create {kind === 'recaptcha' ? 'a "Challenge (v2), checkbox" key' : 'a site'} for <span className="mono">{location.hostname}</span> in the <a href={KEYS_PAGE[kind]} target="_blank" rel="noopener noreferrer">{PROVIDER_NAME[kind]} console</a>. The provider's script runs on the sign-in page and can see its address, including the secret path.</p>
        <FormGrid>
          <TextField label="Site key" mono required value={f.v.site_key} onChange={(v) => { f.set({ site_key: v }); reset(); }} />
          <TextField label="Secret key" type="password" autoComplete="new-password" required={!(p.has_secret && kind === p.captcha)} hint={p.has_secret && kind === p.captcha ? 'Leave empty to keep the current one.' : undefined} value={f.v.secret} onChange={(v) => { f.set({ secret: v }); reset(); }} />
        </FormGrid>
        {changed && (tested
          ? <><div className="strong">Solve it once to check both keys</div><FrameCaptcha key={tested} provider={kind} siteKey={siteKey} onToken={setToken} /></>
          : <div className="row"><Button disabled={siteKey.length < 10 || (!f.v.secret && !(p.has_secret && kind === p.captcha))} onClick={() => setTested(`${kind}${siteKey}${Date.now()}`)}>Test the keys</Button><span className="muted small">Needed before saving, so wrong keys cannot lock you out.</span></div>)}
      </>}
      {kind !== 'off' && <p className="muted small">Locked out? Run <span className="mono">rspanel captcha off</span> on the server.</p>}
    </FormDialog>
  );
}

export function Protection() {
  const q: Query<Data> = useApi<Data>('signin-protection', 30_000);
  const done = () => void q.reload();
  return (
    <Panel title="Sign-in protection"><Load q={q} rows={3}>{({ policy: p, blocked, your_address: me, under_attack }: Data) => <>
      {under_attack && <Banner tone="bad" action={<a className="btn text" href="#/firewall?tab=protection"><span>Protection</span></a>}>Many sign-ins are failing right now. A captcha is asked for every time until it is quiet again.</Banner>}
      {/^(127\.|::1$|unknown$)/.test(me) && location.hostname !== 'localhost' && !location.hostname.startsWith('127.') && <Banner tone="warn">Every visitor appears as {me}, so one attacker could block everyone. Set <span className="mono">trust_proxy = true</span> in the panel configuration if it runs behind a proxy.</Banner>}
      <SettingRow title="Limits" hint={`Block an address for ${time(p.block_minutes)} after ${p.max_failures} failed sign-ins in ${time(p.window_minutes)}. ${p.requests_per_minute ? `Up to ${p.requests_per_minute} requests a minute.` : 'No request limit.'}`}><Button onClick={() => { openDialog((close) => <Limits p={p} close={close} done={done} />); }}>Change</Button></SettingRow>
      <SettingRow title={<span className="row">Captcha<Status tone={p.captcha === 'off' ? 'neutral' : 'ok'}>{PROVIDER_NAME[p.captcha]}</Status></span>} hint={p.captcha === 'off' ? 'Ask visitors to prove they are human before they sign in.' : p.captcha_after ? `Shown after ${p.captcha_after} failed ${p.captcha_after === 1 ? 'attempt' : 'attempts'}.` : 'Shown at every sign-in.'}><Button onClick={() => { openDialog((close) => <Captcha p={p} close={close} done={done} />); }}>Change</Button></SettingRow>
      <SettingRow title="Blocked addresses" hint={blocked.length ? undefined : `None. You are signed in from ${me}.`} />
      {blocked.length > 0 && <ul className="blocked">{blocked.map((b) => (
        <li key={b.address}><span className="mono break grow">{b.address}</span><span className="muted small">{time(b.minutes)} left</span><IconButton icon="lock_open" label={`Unblock ${b.address}`} onClick={async () => { await DEL('signin-protection/block', { address: b.address }); toast('Address unblocked'); await q.reload(); }} /></li>
      ))}</ul>}
    </>}</Load></Panel>
  );
}
