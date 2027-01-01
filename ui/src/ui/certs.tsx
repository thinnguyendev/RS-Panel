/** Where a certificate comes from: the same choice for websites and the panel. */
import { useState } from 'react';
import { fmtTime } from '../format';
import { Banner, FormDialog, Icon, TextArea, useForm } from './index';

export type CertHow = 'acme' | 'self' | 'custom' | 'domain';
export interface CertInfo { days_left: number; issuer: string; expires: number | string; sans?: string[]; self_signed?: boolean }
export const CERT_KIND: Record<string, string> = { acme: "Let's Encrypt, renews itself", waiting: "Waiting for Let's Encrypt", self: 'Self-signed', custom: 'Your own', domain: 'The same as the panel domain', none: 'None' };

const TEXT: Record<CertHow, [string, string]> = {
  acme: ["Let's Encrypt", 'Free, trusted by every browser, and renewed by the panel. The domain has to point at this server.'],
  domain: ['The same as the panel domain', 'Uses its trusted certificate here too, also after each renewal.'],
  self: ['Self-signed', 'Made on this server, valid for ten years. Encrypted, but browsers show a warning. Fine behind Cloudflare or in a private network.'],
  custom: ['Your own', 'Paste a certificate you bought or made. You replace it yourself before it expires.'],
};
export function CertDialog({ title, options, value, note, submit, close }: { title: string; options: CertHow[]; value?: string; note?: string; submit: (how: CertHow, pem: { fullchain: string; key: string }) => Promise<unknown>; close: () => void }) {
  const [how, setHow] = useState<CertHow>(options.includes(value as CertHow) ? (value as CertHow) : options[0]!);
  const f = useForm({ fullchain: '', key: '' });
  return (
    <FormDialog title={title} submit={how === 'acme' ? 'Get certificate' : how === 'custom' ? 'Install certificate' : how === 'self' ? 'Make certificate' : 'Use it'} close={close} onSubmit={() => submit(how, f.v)}>
      <div className="choices" role="radiogroup" aria-label="Where the certificate comes from">
        {options.map((o) => <button key={o} type="button" role="radio" aria-checked={how === o} onClick={() => setHow(o)}><Icon name={how === o ? 'check_circle' : 'radio_button_unchecked'} /><span className="two"><span className="strong">{TEXT[o][0]}</span><span className="muted small">{TEXT[o][1]}</span></span></button>)}
      </div>
      {how === 'custom' && <>
        <TextArea label="Certificate chain (PEM)" mono rows={6} placeholder="-----BEGIN CERTIFICATE-----" required hint="The certificate of the domain first, then those of its issuer." {...f.bind('fullchain')} />
        <TextArea label="Private key (PEM)" mono rows={5} placeholder="-----BEGIN PRIVATE KEY-----" required {...f.bind('key')} />
      </>}
      {how === 'self' && note && <Banner tone="warn">{note}</Banner>}
    </FormDialog>
  );
}
/** Why there is none yet, and when it is tried again. */
export function CertWaiting({ failed, next }: { failed?: { error: string; failed: number } | null; next?: number }) {
  return <Banner tone={failed ? 'warn' : 'info'}><span style={{ whiteSpace: 'pre-wrap' }}>{failed ? `Let's Encrypt has not given a certificate yet, so browsers show a warning. ${failed.error}` : "The panel is getting a certificate from Let's Encrypt. Until then browsers show a warning."}{failed && next ? `\nTried again by itself at ${fmtTime(next)}.` : ''}</span></Banner>;
}
