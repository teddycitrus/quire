# Mistakes and abandoned approaches

Read this before trying a new approach. Each entry says what was tried, why it was dropped, and what to do instead.

## Ruled out up front

- **Web stack (Electron, Tauri, WebView2).** The app must be native. No browser engine, no HTML rendering surface. Book markup is parsed into our own block model and drawn with DirectWrite.
- **Laying out the whole book.** Measured on Pride and Prejudice: 2,565 paragraphs took 389 ms ragged and 464 ms justified (about 150 to 180 us each). Doing that on every font change would stutter. Only lay out blocks near the viewport, and express position and progress as text offsets, never as total pixel height.
- **Paying for speech twice.** ElevenLabs costs about $0.05 per 1,000 characters on Flash, so roughly $25 for a 500,000 character novel. Never synthesize ahead more than a few sentences, and cache every clip on disk.
