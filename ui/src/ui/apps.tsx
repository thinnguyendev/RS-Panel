/** The one way to a program that is missing: its place in the Software page. */
import { isMember } from '../api';
import { href, useRoute } from '../router';
import { Empty, LinkButton, type IconName } from './index';
import type { ReactNode } from 'react';

/** Link that opens the installer for `id` and then offers the way back here. */
export function InstallButton({ id, children = 'Install', kind = 'tonal' }: { id: string; children?: ReactNode; kind?: 'tonal' | 'text' | 'outlined' }) {
  const r = useRoute();
  if (isMember()) return null;
  return <LinkButton kind={kind} icon="download" href={href('/software', { install: id, back: href(r.path, r.query).slice(1) })}>{children}</LinkButton>;
}

/** In place of a page or panel that cannot work without a program. */
export function NeedsApp({ id, name, icon, title, children }: { id: string; name: string; icon: IconName; title?: string; children: ReactNode }) {
  return <Empty icon={icon} title={title ?? `${name} is not installed`} action={<InstallButton id={id}>Install {name}</InstallButton>}>{children}</Empty>;
}
