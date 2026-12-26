/** Browser side of passkeys (WebAuthn). */
import { POST } from '../api';

/** Browsers offer passkeys only on HTTPS pages (or localhost) with a domain name. */
export const passkeysWork = () => isSecureContext && 'PublicKeyCredential' in window && !/^[\d.]+$|^\[/.test(location.hostname);

const raw = (s: string) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
const text = (b: ArrayBuffer) => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');

/** Null when the person closed the browser's window. */
async function ask<T>(run: () => Promise<T | null>): Promise<T | null> {
  try { return await run(); } catch (e) {
    const { name, message } = e as DOMException;
    if (name === 'NotAllowedError' || name === 'AbortError') return null;
    throw new Error(name === 'InvalidStateError' ? 'This device already has a passkey for your account.' : `The browser could not use a passkey: ${message}`);
  }
}

export async function addPasskey(name: string, password: string) {
  const o = await POST('auth/passkeys/start', { password });
  const c = await ask(() => navigator.credentials.create({ publicKey: {
    ...o, challenge: raw(o.challenge), user: { ...o.user, id: raw(o.user.id) },
    excludeCredentials: o.excludeCredentials.map((x: any) => ({ ...x, id: raw(x.id) })),
  } }) as Promise<PublicKeyCredential | null>);
  if (!c) throw new Error('No passkey was created. Try again and confirm on your device.');
  const r = c.response as AuthenticatorAttestationResponse;
  const key = r.getPublicKey?.();
  if (!key) throw new Error('This browser cannot create a passkey the panel understands. Update it or use another one.');
  await POST('auth/passkeys', { name, id: text(c.rawId), client_data: text(r.clientDataJSON), auth_data: text(r.getAuthenticatorData()), public_key: text(key), alg: r.getPublicKeyAlgorithm() });
}

/** False when the person cancelled. */
export async function signInWithPasskey(): Promise<boolean> {
  const o = await POST('auth/passkey/start');
  const c = await ask(() => navigator.credentials.get({ publicKey: { ...o, challenge: raw(o.challenge) } }) as Promise<PublicKeyCredential | null>);
  if (!c) return false;
  const r = c.response as AuthenticatorAssertionResponse;
  await POST('auth/passkey', { id: text(c.rawId), client_data: text(r.clientDataJSON), auth_data: text(r.authenticatorData), signature: text(r.signature) });
  return true;
}
