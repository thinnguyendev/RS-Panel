import { useEffect, useRef, useState } from 'react';
import { apiUrl, can, DEL, enc, isMember, GET, POST, useApi } from '../api';
import { baseName, dirName, fmtBytes, fmtShort, plural } from '../format';
import { go, useQueryState } from '../router';
import { Banner, Button, Checkbox, confirm, Empty, FormDialog, Icon, IconButton, Load, MenuButton, Meter, openDialog, Panel, Search, Table, Tag, TextField, toast, useForm, type RowAction } from '../ui';
import { openEditor } from '../ui/shared';

interface Entry { name: string; path: string; is_dir: boolean; size: number; modified: number; mode: number; symlink: boolean }
const ARCHIVE = /\.(tar\.gz|tgz|tar|zip)$/i;

function Prompt({ title, label, value, hint, submit, run, close }: { title: string; label: string; value: string; hint?: string; submit: string; run: (v: string) => Promise<unknown>; close: () => void }) {
  const f = useForm({ v: value });
  return <FormDialog size="small" title={title} submit={submit} close={close} onSubmit={() => {
    const v = f.v.v.trim();
    if (v.split('/').some((p: string) => p === '..' || p === '.')) throw new Error('The name cannot contain “.” or “..” segments.');
    return run(v);
  }}><TextField label={label} mono required autoFocus hint={hint} {...f.bind('v')} onFocus={(e) => { const dot = e.target.value.lastIndexOf('.'); e.target.setSelectionRange(e.target.value.lastIndexOf('/') + 1, dot > 0 ? dot : e.target.value.length); }} /></FormDialog>;
}
const prompt = (o: Omit<Parameters<typeof Prompt>[0], 'close'>) => { openDialog((close) => <Prompt {...o} close={close} />); };

function Permissions({ e, close, done }: { e: Entry; close: () => void; done: () => Promise<void> }) {
  const f = useForm({ mode: (e.mode & 0o7777).toString(8) });
  const n = /^[0-7]{3,4}$/.test(f.v.mode) ? parseInt(f.v.mode, 8) : null;
  return (
    <FormDialog size="small" title={`Permissions of ${e.name}`} submit="Apply" close={close} disabled={n === null} onSubmit={async () => { await POST('files/chmod', { path: e.path, mode: n }); toast('Permissions changed'); void done(); }}>
      {(['Owner', 'Group', 'Everyone'] as const).map((who, i) => (
        <div className="row" key={who}><span className="grow">{who}</span>{([['Read', 4], ['Write', 2], ['Run', 1]] as const).map(([l, bit]) => {
          const m = bit << ((2 - i) * 3);
          return <Checkbox key={l} label={l} checked={!!((n ?? 0) & m)} onChange={() => f.set({ mode: ((n ?? 0) ^ m).toString(8).padStart(3, '0') })} />;
        })}</div>
      ))}
      <TextField label="Octal mode" mono maxLength={4} {...f.bind('mode')} />
    </FormDialog>
  );
}

interface Fetching { id: number; path: string; host: string; total: number | null; done: number; state: 'running' | 'done' | 'failed'; error: string | null }
function Download({ dir, root, close, started }: { dir: string; root: string; close: () => void; started: () => void }) {
  const f = useForm({ url: '', name: '' });
  return (
    <FormDialog title="Download from a link" submit="Download" close={close} onSubmit={async () => {
      const r = await POST('files/fetch', { url: f.v.url.trim(), name: f.v.name.trim(), path: dir });
      toast(`Downloading ${baseName(r.path)}`);
      started();
    }}>
      <TextField label="Address" mono required autoFocus type="url" placeholder="https://example.com/archive.zip" hint="A direct address, or the sharing link of a public Google Drive file. Google Docs, Sheets and Slides arrive as Office files." {...f.bind('url')} />
      <TextField label="Save as (optional)" mono hint={`Into ${[root, dir].filter(Boolean).join('/') || '/'}. The server downloads it, so you can close this page.`} {...f.bind('name')} />
    </FormDialog>
  );
}
/** Downloads that run on the server, with what became of the finished ones. */
function Downloads({ list, reload }: { list: Fetching[]; reload: () => Promise<void> }) {
  if (!list.length) return null;
  return (
    <ul className="blocked">{list.map((t) => (
      <li key={t.id}>
        <Icon name={t.state === 'failed' ? 'error' : t.state === 'done' ? 'check_circle' : 'download'} />
        <span className="grow break"><span className="strong">{baseName(t.path)}</span> <span className="muted small">{t.state === 'failed' ? t.error : t.state === 'done' ? `${fmtBytes(t.done)} from ${t.host}` : `${fmtBytes(t.done)}${t.total ? ` of ${fmtBytes(t.total)}` : ''} from ${t.host}`}</span></span>
        {t.state === 'running' && t.total !== null && t.total > 0 && <span style={{ inlineSize: 90 }}><Meter value={(t.done / t.total) * 100} warn={101} bad={102} label="Progress" /></span>}
        <IconButton icon="close" label={t.state === 'running' ? 'Cancel download' : 'Dismiss'} onClick={async () => { await DEL(`files/fetch/${t.id}`); await new Promise((r) => setTimeout(r, t.state === 'running' ? 400 : 0)); await reload(); }} />
      </li>
    ))}</ul>
  );
}

export default function Files() {
  const [cwd, setCwd] = useQueryState('path', '');
  const q = useApi<{ root: string; entries: Entry[] }>(`files/list?path=${enc(cwd)}`);
  const [find, setFind] = useState('');
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [progress, setProgress] = useState<number | null>(null);
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const open = (p: string) => { setCwd(p); setPicked(new Set()); setFind(''); };
  const terminal = (dir: string) => go('/terminal', { dir });
  const join = (n: string) => (cwd ? `${cwd}/${n}` : n);
  const done = async (msg: string) => { toast(msg); setPicked(new Set()); await q.reload(); };
  const root = q.data?.root ?? '';
  // Poll only while something is being downloaded.
  const [busy, setBusy] = useState(false);
  const dl = useApi<{ downloads: Fetching[] }>(can('files.edit') ? 'files/fetch' : null, busy ? 1500 : 0);
  const running = dl.data?.downloads.filter((t) => t.state === 'running').length ?? 0;
  const before = useRef(0);
  const reloadList = q.reload;
  useEffect(() => {
    setBusy(running > 0);
    if (running < before.current) void reloadList();
    before.current = running;
  }, [running, reloadList]);
  const parts = cwd.split('/').filter(Boolean);
  const chosen = q.data?.entries.filter((e) => picked.has(e.path)) ?? [];

  const edit = async (path: string) => {
    const r = await GET(`files/read?path=${enc(path)}`);
    if (r.binary) throw new Error('This is a binary file. Download it instead.');
    openEditor({ title: baseName(path), meta: `${root}/${dirName(path)}`, name: path, text: r.content, keepOpen: true, save: !can('files.edit') ? undefined : async (content) => { await POST('files/write', { path, content }); void q.reload(); } });
  };
  // fetch() cannot report upload progress, XHR can.
  const upload = (files: FileList | File[]) => new Promise<void>((resolve, reject) => {
    if (!files.length) return resolve();
    const form = new FormData();
    form.append('path', cwd);
    for (const f of files) form.append('files', f, f.name);
    const x = new XMLHttpRequest();
    x.open('POST', apiUrl('files/upload'));
    x.upload.onprogress = (e) => setProgress(e.lengthComputable ? e.loaded / e.total : 0);
    x.onloadend = () => {
      setProgress(null);
      if (x.status >= 200 && x.status < 300) { void done(`Uploaded ${plural(files.length, 'file')}`); return resolve(); }
      let m = x.status ? `Upload failed (${x.status})` : 'Upload failed: the connection was lost';
      try { m = JSON.parse(x.responseText).error || m; } catch { /* keep */ }
      reject(new Error(m));
    };
    x.send(form);
  }).catch((e) => toast((e as Error).message, 'error'));

  const remove = async (list: Entry[]) => {
    const one = list.length === 1 ? list[0]! : null;
    if (!(await confirm({ title: one ? `Delete ${one.name}?` : `Delete ${plural(list.length, 'item')}?`, body: list.some((e) => e.is_dir) ? 'Folders are removed with everything inside. This cannot be undone.' : 'This cannot be undone.', action: 'Delete', danger: true }))) return;
    for (const e of list) await POST(`files/delete?path=${enc(e.path)}`);
    await done('Deleted');
  };
  const stamp = () => new Date().toISOString().replace(/\D/g, '').slice(0, 12);
  const archive = (list: Entry[]) => prompt({ title: 'Create archive', label: 'Archive name', value: join(`${list.length === 1 ? list[0]!.name : 'archive'}-${stamp()}.tar.gz`), hint: `Inside ${root}`, submit: 'Create', run: async (dest) => { await POST('files/archive', { paths: list.map((e) => e.path), dest }); await done('Archive created'); } });

  return (
    <div className={over ? 'drop' : undefined}
      onDragOver={(e) => { if (can('files.edit') && e.dataTransfer.types.includes('Files')) { e.preventDefault(); setOver(true); } }}
      onDragLeave={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node)) setOver(false); }}
      onDrop={(e) => { e.preventDefault(); setOver(false); if (can('files.edit')) void upload([...e.dataTransfer.files]); }}>
      <Panel>
        <header className="panel-head">
          {parts.length > 0 && <IconButton icon="arrow_upward" label="Parent folder" onClick={() => open(dirName(cwd))} />}
          <nav className="crumbs" aria-label="Folder" key={cwd} ref={(e) => { if (e) e.scrollLeft = e.scrollWidth; }}>
            <button type="button" onClick={() => open('')}>{root || (isMember() ? 'Websites' : '/')}</button>
            {parts.map((p, i) => <span className="row" style={{ gap: 0 }} key={i}><Icon name="chevron_right" /><button type="button" onClick={() => open(parts.slice(0, i + 1).join('/'))}>{p}</button></span>)}
          </nav>
          <Search value={find} onChange={setFind} />
          {!isMember() && <IconButton icon="terminal" label="Open terminal here" onClick={() => terminal(cwd)} />}
          <IconButton icon="refresh" label="Refresh" onClick={q.reload} />
          {can('files.edit') && <><MenuButton label="New" icon="add" items={[
            { label: 'New file', icon: 'description', onClick: () => prompt({ title: 'New file', label: 'Name', value: '', hint: 'Use slashes to create it in a subfolder.', submit: 'Create', run: async (n) => { await POST('files/write', { path: join(n), content: '', create_only: true }); await q.reload(); await edit(join(n)); } }) },
            { label: 'New folder', icon: 'folder', onClick: () => prompt({ title: 'New folder', label: 'Name', value: '', submit: 'Create', run: async (n) => { await POST('files/mkdir', { path: join(n) }); await done('Folder created'); } }) },
            { label: 'Download from a link or Google Drive', icon: 'link', onClick: () => { openDialog((close) => <Download dir={cwd} root={root} close={close} started={() => { void dl.reload(); void q.reload(); }} />); } },
          ]} />
          <Button icon="upload" kind="filled" busy={progress !== null} onClick={() => input.current?.click()}>{progress === null ? 'Upload' : `${Math.round(progress * 100)}%`}</Button>
          <input ref={input} type="file" multiple hidden onChange={(e) => { const f = [...(e.target.files ?? [])]; e.target.value = ''; void upload(f); }} /></>}
        </header>
        {chosen.length > 0 && (
          <Banner tone="info" action={<><Button kind="text" icon="folder_zip" onClick={() => archive(chosen)}>Archive</Button><Button kind="text" danger icon="delete" onClick={() => remove(chosen)}>Delete</Button><IconButton icon="close" label="Clear selection" onClick={() => setPicked(new Set())} /></>}>{plural(chosen.length, 'item')} selected</Banner>
        )}
        <Downloads list={dl.data?.downloads ?? []} reload={dl.reload} />
        <Load q={q} rows={10}>{(d) => (
          <Table rows={d.entries} id={(e) => e.path} limit={300} filter={[find, (e) => e.name]} empty={<Empty icon="folder_open" title="This folder is empty">Drop files here or use Upload.</Empty>}
            selected={{ has: (e) => picked.has(e.path), toggle: (e, on) => setPicked((s) => { const n = new Set(s); if (on) n.add(e.path); else n.delete(e.path); return n; }), all: (on) => setPicked(new Set(on ? d.entries.map((e) => e.path) : [])) }}
            onOpen={(e) => (e.is_dir ? open(e.path) : void edit(e.path).catch((x) => toast(x.message, 'error')))}
            columns={[
              { head: 'Name', grow: true, sort: (e) => `${e.is_dir ? 0 : 1}${e.name.toLowerCase()}`, cell: (e) => <span className="name"><Icon name={e.is_dir ? 'folder' : ARCHIVE.test(e.name) ? 'folder_zip' : 'description'} filled={e.is_dir} /><span className="clip">{e.name}</span>{e.symlink && <Tag>link</Tag>}</span> },
              { head: 'Size', end: true, sort: (e) => (e.is_dir ? -1 : e.size), cell: (e) => (e.is_dir ? '' : fmtBytes(e.size)) },
              { head: 'Modified', sort: (e) => e.modified, cell: (e) => <span className="nowrap">{fmtShort(e.modified)}</span> },
              { head: 'Mode', cell: (e) => <span className="mono">{(e.mode & 0o7777).toString(8)}</span> },
            ]}
            actions={(e) => [
              e.is_dir && !isMember() && { label: 'Open terminal here', icon: 'terminal', onClick: () => terminal(e.path) },
              !e.is_dir && { label: 'Download', icon: 'download', main: true, download: true, href: apiUrl(`files/download?path=${enc(e.path)}`) },
              !e.is_dir && { label: 'Edit', icon: 'edit', onClick: () => edit(e.path) },
              ...(!can('files.edit') ? [] : ([ARCHIVE.test(e.name) && { label: 'Extract', icon: 'unarchive', onClick: () => prompt({ title: `Extract ${e.name}`, label: 'Into folder', value: e.path.replace(ARCHIVE, ''), submit: 'Extract', run: async (dest) => { await POST('files/extract', { path: e.path, dest }); await done('Extracted'); } }) },
              { label: 'Rename or move', icon: 'drive_file_move', onClick: () => prompt({ title: `Rename ${e.name}`, label: 'New path', value: e.path, hint: `Inside ${root}. Change the folder to move it.`, submit: 'Save', run: async (to) => { if (to !== e.path) { await POST('files/rename', { from: e.path, to }); await done('Renamed'); } } }) },
              { label: 'Copy', icon: 'file_copy', onClick: () => prompt({ title: `Copy ${e.name}`, label: 'Destination', value: `${e.path}.copy`, submit: 'Copy', run: async (to) => { await POST('files/copy', { from: e.path, to }); await done('Copied'); } }) },
              { label: 'Archive', icon: 'archive', onClick: () => archive([e]) },
              { label: 'Permissions', icon: 'key', onClick: () => { openDialog((close) => <Permissions e={e} close={close} done={q.reload} />); } },
              { label: 'Delete', icon: 'delete', danger: true, onClick: () => remove([e]) }] as (RowAction | false)[])),
            ]} />
        )}</Load>
      </Panel>
    </div>
  );
}
