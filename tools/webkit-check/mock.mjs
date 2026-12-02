// Wire shapes follow src/lib/ipc.ts and src/lib/types.ts. Paths are virtual.
export const toolPhases = {
  compress: 3, 'crop-stretch': 2, converter: 10, upscale: 6, 'remove-background': 7,
  repix: 9, 'texture-ripper': 5, 'ico-generator': 9, metadata: 9, 'color-picker': 9,
  'sprite-sheet': 9, 'text-styler': 9, 'font-maker': 15, 'pdf-editor': 11, editor: 14, downloader: 16,
}

export function mockTauri({ tools, design, screen, loaded }) {
  const fixturePath = '/webkit-check/fixture.png'
  const pdfPath = '/webkit-check/fixture.pdf'
  const width = 320
  const height = 192
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const ctx = canvas.getContext('2d')
  const image = ctx.createImageData(width, height)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const offset = (y * width + x) * 4
      image.data[offset] = Math.round(255 * x / (width - 1))
      image.data[offset + 1] = Math.round(255 * y / (height - 1))
      image.data[offset + 2] = (Math.floor(x / 16) + Math.floor(y / 16)) % 2 ? 215 : 38
      image.data[offset + 3] = 255
    }
  }
  ctx.putImageData(image, 0, 0)
  const imageUrl = canvas.toDataURL('image/png')
  const fixture = { path: fixturePath, name: 'fixture.png', ext: 'png', kind: 'image', bytes: 4096,
    width, height, pixelArtHint: false }
  const pdf = { ...fixture, path: pdfPath, name: 'fixture.pdf', ext: 'pdf', kind: 'pdf', width: null, height: null }
  const staged = { path: fixturePath, width, height, bytes: 1536 }
  const launch = screen === 'settings' || (screen === 'home' && !loaded) ? [] : [{
    tool: screen === 'home' ? null : screen, action: screen === 'home' ? 'home' : null,
    quick: false, files: loaded ? [screen === 'pdf-editor' ? pdfPath : fixturePath] : [],
  }]
  const pack = (id) => ({ id, installed: { id, version: 'fixture', files: [], licenses: [], size: 4096 },
    downloadSize: null, version: 'fixture' })
  const settings = {
    version: 2, general: { language: 'en' },
    appearance: { design, theme: 'photoshop', reducedMotion: true, userThemes: [],
      colors: { base: '#535353', accent: '#1473e6', text: '#f0f0f0', board: '#282828', work: '#282828' } },
    output: { location: 'folder', folder: null, nameTemplate: '{name}_{tool}', conflict: 'add-number', openFolderAfterSaveAll: false },
    privacy: { stripMetadata: true, allowNetwork: false },
    performance: { gpuIndex: null, upscaleTile: 0, upscaleModels: null, threads: 0 },
    shell: { contextMenu: true, tools: tools.map(({ id }) => id), quickProgress: true },
    updates: { checkOnStart: false, dismissed: null },
    editor: { gradientFolder: null, snapEdges: true, snapCenters: true, psdUntagged: 'srgb' },
    downloader: { autoUpdate: false, nightly: false, saveWhenDone: false, folder: null,
      mode: 'video', height: null, audioFormat: 'mp3', bitrate: 192, tags: false, h264: true },
    hotkeys: {},
  }
  const responses = {
    list_tools: tools, get_settings: settings, get_system_languages: ['en'], take_initial_launch: launch,
    default_output_folder: '/webkit-check/output',
    win11_menu_status: { supported: true, available: true, installed: false },
    mcp_clients: [], mcp_command: 'morytools mcp', editor_fonts: ['Arial', 'Verdana'],
    list_packs: ['ffmpeg', 'mupdf', 'realesrgan', 'onnxruntime', 'birefnet'].map(pack),
    upscale_models: [{ name: 'fixture-x4', scales: [4], dir: '/webkit-check/models', builtin: true }],
    downloader_status: { version: 'fixture', lastCheck: null },
    compress_image: staged, remove_bg_mask: { path: fixturePath, width, height, provider: 'cpu', millis: 1 },
    remove_bg_prepare: null, remove_bg_preview: fixturePath, remove_bg_render: staged,
    convert_formats: ['png', 'jpeg', 'webp'].map((format) => ({ format, group: 'image' })),
    convert_targets: ['jpeg', 'webp'].map((format) => ({ format, packs: [] })),
    metadata_read: { groups: [{ id: 'file', fields: [{ name: 'Format', value: 'PNG', private: false }] }],
      modes: ['all'], width, height, position: null },
    text_styles: [{ id: 'bold', group: 'fancy', latin: true, tunable: false, random: false }],
    style_text: [{ id: 'bold', text: 'Synthetic text' }], text_render: staged,
    ascii_fonts: [{ family: 'Courier New', mono: true }],
    editor_gradient_presets: { folder: '/webkit-check/gradients', presets: [], broken: [] },
    font_project_load: null, probe_animation: null, pdf_languages: [], editor_patterns: [],
    pdf_info: { pages: [{ width: 320, height: 192, rotate: 0 }], needsPassword: false },
    pdf_render: [fixturePath], repix_render: { ...staged, palette: [[40, 80, 120]] },
    ascii_make: { path: fixturePath, text: 'Synthetic ASCII', columns: 15, rows: 1, width, height, fontSize: 16 },
    color_palette: [{ rgb: [40, 80, 120], share: 1 }], sprite_slice_rects: [{ x: 0, y: 0, width: 32, height: 32 }],
    'plugin:window|is_maximized': false, 'plugin:window|is_fullscreen': false,
    'plugin:window|is_visible': true, 'plugin:event|unlisten': null, cancel_job: null,
  }

  const callbacks = new Map()
  const listeners = new Map()
  let nextCallback = 0
  let nextEvent = 0
  const log = { commands: [], unhandled: [], assets: [], windowErrors: [], imageUrl }
  window.addEventListener('error', (event) => {
    if (event.message) log.windowErrors.push({ message: event.message, file: event.filename, line: event.lineno })
  })
  window.__webkitCheck = log
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
    transformCallback(callback) {
      const id = ++nextCallback
      callbacks.set(id, callback)
      return id
    },
    unregisterCallback: (id) => callbacks.delete(id),
    convertFileSrc(path) {
      log.assets.push(path)
      if (path === fixturePath || /^\/webkit-check\/ico-\d+\.png$/.test(path)) return imageUrl
      log.unhandled.push(`asset: ${path}`)
      return 'data:,'
    },
    async invoke(command, args) {
      log.commands.push(command)
      if (command === 'take_initial_launch') return launch.splice(0)
      if (command === 'probe_files') return args.paths.flatMap((path) => path === fixturePath ? [fixture] : path === pdfPath ? [pdf] : [])
      if (command === 'ico_generate') return { ...staged,
        previews: args.params.sizes.map(({ size }) => ({ size, path: `/webkit-check/ico-${size}.png` })) }
      if (command === 'plugin:event|listen') {
        const id = ++nextEvent
        listeners.set(id, args.handler)
        return id
      }
      if (Object.hasOwn(responses, command)) return structuredClone(responses[command])
      log.unhandled.push(command)
      throw { code: 'harness-unmocked', message: `Unmocked Tauri command: ${command}` }
    },
  }
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(_event, id) {
      callbacks.delete(listeners.get(id))
      listeners.delete(id)
    },
  }
}
