import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// Keep the packaged bundle parseable by the system WebView that ships with
// supported Android releases. Vite 7 defaults to Chrome 107+, which left the
// stock Android 11 WebView (Chromium 83) with a blank page after a SyntaxError
// on logical assignment (`||=`, `??=`, `&&=`). Any release claiming API 24+
// must also keep runtime-API usage above that WebView's baseline. Older APIs
// that transitive dependencies require are installed before the module entry.
export default defineConfig({
  plugins: [vue()],
  base: './',
  build: { target: ['chrome83', 'safari15'] },
})
