# Mistakes and abandoned approaches

Read this before trying a new approach. Each entry says what was tried, why it was dropped, and what to do instead.

## Ruled out up front

- **Web stack (Electron, Tauri, WebView2).** The app must be native. No browser engine, no HTML rendering surface. Book markup is parsed into our own block model and drawn with DirectWrite.
- **Laying out the whole book.** Measured on Pride and Prejudice: 2,565 paragraphs took 389 ms ragged and 464 ms justified (about 150 to 180 us each). Doing that on every font change would stutter. Only lay out blocks near the viewport, and express position and progress as text offsets, never as total pixel height.
- **Paying for speech twice.** ElevenLabs costs about $0.05 per 1,000 characters on Flash, so roughly $25 for a 500,000 character novel. Never synthesize ahead more than a few sentences, and cache every clip on disk.

## Found while building

- **Soft hyphens in DirectWrite.** Lines break at U+00AD but no hyphen is ever drawn. Do not rely on it. The typesetter finds lines that end in one and draws the hyphen itself.
- **DirectWrite has no first line indent.** Leading character spacing on the first letter does the same job, survives justification and hit testing, and needs no extra characters.
- **Kokoro on sherpa-onnx 2.x.** Since 2.0 the runtime ignores espeak data, so words missing from the word list are silently skipped. In a novel that means most names. Supertonic 3 reads raw characters and does not have the problem.
- **COM is per thread.** Any worker that touches Windows PDF, imaging, speech or audio must call `CoInitializeEx` itself. A test tool that initialises COM on its main thread hides the omission. Test through `examples/drive.rs`, which loads books the way the app does.
- **Exiting while speech is being made.** Unloading onnxruntime while it computes crashes the process. Save first, then end the process directly.
- **`panic = "abort"`.** Third party PDF text code can panic on odd files. Release builds must unwind so one bad file shows a message instead of closing the app.
- **ffmpeg drawtext without `fontfile`.** Crashes on this PC because there is no fontconfig. Pass a font file when making test pictures.
- **Opening a PDF on a temporary thread.** `Windows.Data.Pdf` keeps working but draws every page blank, with no error, after the thread that opened the document exits. Keeping COM alive on other threads does not help. Each PDF now owns a thread for its whole life.
- **Assuming long paragraphs made Chinese slow.** Splitting them changed nothing for the slow page. Timing each stage showed the cost was ClearType overflowing Direct2D's glyph cache (6.2 ms a frame, 0.48 ms in grayscale). Measure the stage before writing the fix. The splitting stayed because it does help paragraphs beyond 2,400 characters.
- **`PdfPage.RenderToStreamAsync`.** About 120 ms a page, because it encodes a 64-bit picture file that then has to be decoded. `IPdfRendererNative` draws the same page in about 15 ms.
- **Dynamic C runtime.** The default Rust build needs `VCRUNTIME140.dll`, which a fresh Windows install may lack. `.cargo/config.toml` links it statically.
