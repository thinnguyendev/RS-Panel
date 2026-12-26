import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

/** Write a .gz next to every text asset; the panel serves it as-is. */
function precompress() {
  let out;
  const walk = (dir) =>
    readdirSync(dir).forEach((n) => {
      const p = join(dir, n);
      if (statSync(p).isDirectory()) return walk(p);
      if (/\.(js|css|svg)$/.test(n) && statSync(p).size > 1024) writeFileSync(`${p}.gz`, gzipSync(readFileSync(p), { level: 9 }));
    });
  return {
    name: 'precompress',
    apply: 'build',
    configResolved: (c) => { out = c.build.outDir; },
    closeBundle: () => walk(out),
  };
}

export default defineConfig({
  // The panel lives under a secret path that is unknown at build time.
  base: './',
  plugins: [react(), precompress()],
  build: { outDir: join(import.meta.dirname, '../web'), emptyOutDir: true, target: 'es2022', chunkSizeWarningLimit: 700 },
  server: { proxy: { '/api': 'http://127.0.0.1:18080', '/ws': { target: 'ws://127.0.0.1:18080', ws: true } } },
});
