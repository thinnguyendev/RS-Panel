/** Captcha widgets: the panel's own picture, and a frame for Google or hCaptcha. */
import { useCallback, useEffect, useRef, useState } from 'react';
import { BASE, GET, qs } from '../api';
import { Banner, IconButton, Skeleton, TextField } from './index';

export type Provider = 'off' | 'simple' | 'recaptcha' | 'hcaptcha';
export interface CaptchaInfo { provider: Provider; site_key: string }
export const PROVIDER_NAME: Record<Provider, string> = { off: 'Off', simple: 'Characters in a picture', recaptcha: 'Google reCAPTCHA', hcaptcha: 'hCaptcha' };

/** Reports "id:text" on every keystroke. Change `round` to get a new picture. */
export function PictureCaptcha({ round, onChange }: { round: number; onChange: (token: string) => void }) {
  const [pic, setPic] = useState<{ id: string; svg: string } | null>(null);
  const [text, setText] = useState('');
  const [error, setError] = useState('');
  const report = useRef(onChange);
  report.current = onChange;
  const load = useCallback(async () => {
    setText('');
    report.current('');
    try { setPic(await GET('auth/captcha')); setError(''); } catch (e) { setError((e as Error).message); }
  }, []);
  useEffect(() => { void load(); }, [load, round]);
  return (
    <div className="stack tight">
      <div className="captcha-pic">
        {pic ? <div role="img" aria-label="Picture with 5 characters" dangerouslySetInnerHTML={{ __html: pic.svg }} /> : <span />}
        <IconButton icon="refresh" label="New picture" onClick={load} />
      </div>
      {error && <Banner tone="bad">{error}</Banner>}
      <TextField label="Characters in the picture" mono required maxLength={5} value={text} onChange={(v) => { setText(v); report.current(pic && v.trim() ? `${pic.id}:${v.trim()}` : ''); }} />
    </div>
  );
}

/** The provider's script runs in its own page so the panel's stays strict. */
export function FrameCaptcha({ provider, siteKey, onToken }: { provider: Provider; siteKey: string; onToken: (token: string) => void }) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [error, setError] = useState('');
  const [ready, setReady] = useState(false);
  const report = useRef(onToken);
  report.current = onToken;
  useEffect(() => {
    const f = (e: MessageEvent) => {
      if (e.origin !== location.origin || e.source !== ref.current?.contentWindow || e.data?.source !== 'rspanel-captcha') return;
      if (e.data.error) setError(e.data.error);
      if (e.data.ready) { setReady(true); setError(''); }
      if (typeof e.data.token === 'string') report.current(e.data.token);
    };
    addEventListener('message', f);
    return () => removeEventListener('message', f);
  }, []);
  return (
    <>
      {error && <Banner tone="bad">{error}</Banner>}
      {!ready && !error && <Skeleton rows={2} />}
      <iframe ref={ref} className="captcha-frame" title={PROVIDER_NAME[provider]} src={`${BASE}captcha.html?${qs({ p: provider, k: siteKey, theme: document.documentElement.dataset.theme })}`} />
    </>
  );
}
