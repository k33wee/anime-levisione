import { readFileSync } from 'node:fs';
import { createReadStream, existsSync, statSync } from 'node:fs';
import { dirname, extname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, '../..');

/**
 * Serves repository artwork without copying it into the app: the brand icon
 * (`/icon.svg`) is shipped, while `/demo/*` (offline screenshot fixtures) exists
 * only on the dev server for the browser preview and `tauri dev -- --demo`.
 */
function repositoryArtwork(): Plugin {
  const icon = join(repo, 'docs/branding/icon.svg');
  const fixtures = join(repo, 'docs/screenshots/fixtures');
  const types: Record<string, string> = {
    '.svg': 'image/svg+xml',
    '.png': 'image/png',
    '.json': 'application/json',
  };
  const send = (res: any, file: string) => {
    res.setHeader('Content-Type', types[extname(file)] ?? 'application/octet-stream');
    createReadStream(file).pipe(res);
  };
  return {
    name: 'anime-levisione-artwork',
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const url = (req.url ?? '').split('?')[0];
        if (url === '/icon.svg') return send(res, icon);
        if (url.startsWith('/demo/')) {
          const file = join(fixtures, url.slice('/demo/'.length));
          if (existsSync(file) && statSync(file).isFile()) return send(res, file);
        }
        next();
      });
    },
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'icon.svg', source: readFileSync(icon) });
    },
  };
}

export default defineConfig({
  plugins: [react(), repositoryArtwork()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: ['es2022', 'safari14', 'chrome105'],
    minify: 'esbuild',
    sourcemap: false,
  },
});
