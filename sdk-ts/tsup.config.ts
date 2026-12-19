import { defineConfig } from 'tsup';

// Published build (pnpm build:dist): ES modules + bundled types in dist/. The workspace itself runs on src/.
export default defineConfig({
  entry: { 'index': 'src/index.ts', 'edge': 'src/edge.ts' },
  format: ['esm'],
  dts: true,
  clean: true,
  target: 'node18',
  sourcemap: false,
  outDir: 'dist',
  // The local CDP server for remoteBrowser() lives in the engine sources (the `unstuck desktop connect` CLI and the
  // engine binary use it too) but the published @velmlabs/unstuck-engine is only the binary launcher, so it is bundled
  // here. remoteBrowser() imports it lazily, so it lands in its own chunk; its `ws` import stays external (a dependency).
  noExternal: [/^@velmlabs\/unstuck-engine\/desktop-server$/],
});
