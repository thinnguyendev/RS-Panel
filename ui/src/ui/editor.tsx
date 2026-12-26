/** Code editor (CodeMirror 6). Loaded on demand; import through `CodeEditor`. */
import { indentWithTab } from '@codemirror/commands';
import { StreamLanguage } from '@codemirror/language';
import { Compartment, EditorState, type Extension } from '@codemirror/state';
import { oneDark } from '@codemirror/theme-one-dark';
import { EditorView, keymap } from '@codemirror/view';
import { basicSetup } from 'codemirror';
import { useEffect, useRef } from 'react';
import { resolvedTheme, usePrefs } from '../prefs';

async function language(name: string): Promise<Extension> {
  const base = name.split('/').pop()!.toLowerCase();
  const ext = base.includes('.') ? base.split('.').pop()! : base;
  switch (ext) {
    case 'js': case 'mjs': case 'cjs': case 'jsx': case 'ts': case 'tsx':
      return (await import('@codemirror/lang-javascript')).javascript({ jsx: ext.endsWith('x'), typescript: ext.startsWith('t') });
    case 'json': return (await import('@codemirror/lang-json')).json();
    case 'html': case 'htm': case 'vue': case 'svelte': case 'xml': case 'svg': return (await import('@codemirror/lang-html')).html();
    case 'css': case 'scss': case 'less': return (await import('@codemirror/lang-css')).css();
    case 'php': return (await import('@codemirror/lang-php')).php();
    case 'py': return (await import('@codemirror/lang-python')).python();
    case 'sql': return (await import('@codemirror/lang-sql')).sql();
    case 'md': case 'markdown': return (await import('@codemirror/lang-markdown')).markdown();
    case 'yml': case 'yaml': return (await import('@codemirror/lang-yaml')).yaml();
    case 'nginx': case 'conf': case 'vhost': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/nginx')).nginx);
    case 'sh': case 'bash': case 'zsh': case 'env': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/shell')).shell);
    case 'toml': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/toml')).toml);
    case 'ini': case 'cfg': case 'properties': case 'service': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/properties')).properties);
    case 'rs': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/rust')).rust);
    case 'go': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/go')).go);
    case 'dockerfile': return StreamLanguage.define((await import('@codemirror/legacy-modes/mode/dockerfile')).dockerFile);
    default: return [];
  }
}

export default function Editor({ value, onChange, onSave, name, readOnly, wrap }: {
  value: string; onChange?: (v: string) => void; onSave?: () => void; name: string; readOnly?: boolean; wrap?: boolean;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView>(null);
  const parts = useRef({ lang: new Compartment(), theme: new Compartment(), wrap: new Compartment(), ro: new Compartment() }).current;
  const cb = useRef({ onChange, onSave });
  cb.current = { onChange, onSave };
  usePrefs();
  const dark = resolvedTheme() === 'dark';

  useEffect(() => {
    const v = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: value,
        extensions: [
          keymap.of([{ key: 'Mod-s', preventDefault: true, run: () => { cb.current.onSave?.(); return true; } }, indentWithTab]),
          basicSetup, parts.lang.of([]), parts.theme.of(dark ? oneDark : []), parts.wrap.of(wrap ? EditorView.lineWrapping : []), parts.ro.of(EditorState.readOnly.of(!!readOnly)),
          EditorView.updateListener.of((u) => { if (u.docChanged) cb.current.onChange?.(u.state.doc.toString()); }),
        ],
      }),
    });
    view.current = v;
    if (!readOnly && matchMedia('(pointer: fine)').matches) v.focus();
    return () => v.destroy();
    // The editor owns the document after mount.
    // eslint-disable-next-line
  }, []);
  useEffect(() => {
    let live = true;
    void language(name).then((l) => { if (live) view.current?.dispatch({ effects: parts.lang.reconfigure(l) }); });
    return () => { live = false; };
  }, [name, parts]);
  useEffect(() => { view.current?.dispatch({ effects: parts.theme.reconfigure(dark ? oneDark : []) }); }, [dark, parts]);
  useEffect(() => { view.current?.dispatch({ effects: parts.wrap.reconfigure(wrap ? EditorView.lineWrapping : []) }); }, [wrap, parts]);
  return <div className="code" ref={host} />;
}
