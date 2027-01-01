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
- **COM is per thread.** Any worker that touches Windows PDF, imaging, speech or audio must call `shell::com()` first. A test tool that initialises COM on its main thread hides the omission. Test through `examples/drive.rs`, which loads books the way the app does.
- **Exiting while speech is being made.** Unloading onnxruntime while it computes crashes the process. Save first, then end the process directly.
- **`panic = "abort"`.** Third party PDF text code can panic on odd files. Release builds must unwind so one bad file shows a message instead of closing the app.
- **ffmpeg drawtext without `fontfile`.** Crashes on this PC because there is no fontconfig. Pass a font file when making test pictures.
- **Opening a PDF on a temporary thread.** `Windows.Data.Pdf` keeps working but draws every page blank, with no error, after the thread that opened the document exits. Keeping COM alive on other threads does not help. Each PDF now owns a thread for its whole life.
- **Assuming long paragraphs made Chinese slow.** Splitting them changed nothing for the slow page. Timing each stage showed the cost was ClearType overflowing Direct2D's glyph cache (6.2 ms a frame, 0.48 ms in grayscale). Measure the stage before writing the fix. The splitting stayed because it does help paragraphs beyond 2,400 characters.
- **`PdfPage.RenderToStreamAsync`.** About 120 ms a page, because it encodes a 64-bit picture file that then has to be decoded. `IPdfRendererNative` draws the same page in about 15 ms.
- **Dynamic C runtime.** The default Rust build needs `VCRUNTIME140.dll`, which a fresh Windows install may lack. `.cargo/config.toml` links it statically.
- **Fewer steps to speed up the natural voice.** With 2 steps a recognizer gets a third of the words wrong, and 3 is noticeably worse than 5 for some voices. Five is the floor. To start sooner, make the first piece of text shorter instead (`QUICK` in `src/speech/split.rs`).
- **Trusting counts inside a file.** Damaged Kindle files could ask for billions of loop rounds. Every count read from a book is now limited by how much data is really there. Run `QUIRE_FUZZ=700 cargo test --release --test formats broken` after touching a parser.
- **Wheel direction checked only on the page.** Lists used the opposite sign and nobody noticed until a screenshot did not move. `tests/reading.rs` now checks both.
- **Colours that hide the controls.** A custom page and text colour with no contrast made the whole app invisible, including the way back. Controls now use `Palette::ink`, which is always legible. Only book text uses `Palette::text`.
- **Benchmarks on a busy PC.** Timings doubled when other programs were running. Compare two builds in the same minute, never against numbers from earlier.
- **Tests in the Temp folder.** Windows removes old files there when the disk is nearly full, so tools and samples vanished halfway through. Fixtures belong in `tests/samples`.
- **Letting worker threads start and stop COM.** The bindings cache pointers into Windows' libraries for good, but Windows unloads those libraries when the last thread that called `CoInitializeEx` ends. The next voice list then jumped into freed memory. `shell::com()` keeps COM on for the whole process. Never call `CoInitializeEx` with the multithreaded flag directly.
- **A regression test that never failed.** Two versions of the test for that crash passed without the fix, so they proved nothing. Run a new test against the broken code first. A vectored exception handler that prints a backtrace found the exact line in one run.
- **Hiding themes under "Text".** Dark mode, contrast and warmth existed from the start, but only inside a panel named after something else and only with a book open. The user reasonably concluded there was no dark mode. A feature people look for by name gets its own labelled button, on every screen where it applies.
- **Two windows, one settings file.** The last window to save won, and an older build erased the day and night presets of a newer one. Windows now take over each other's changes when they come to the front, and saving keeps entries it does not recognise.
- **Text the same colour as the page.** Choosing a black page while the text was dark made the book vanish. Book text is now moved away from the page colour until it has a contrast of 3. Plain white was the first fix, but it is too bright for a dark room.
- **Opening a second window for the user.** Leaving an old build open beside a new one, looking the same, made it seem that features had disappeared. Replace the old window, or do not open a new one.
- **Gliding as the only auto-scroll.** Text that never stops moving hurt the user's eyes. Steps show a still block and then jump. The gliding one stays as a choice.
- **Teaching the pace with key presses.** Pressing S four times while reading was a chore, and four gaps are a poor sample. The pace is now taken from a few minutes of ordinary reading, without asking for anything (`src/pace.rs`).
- **Measuring reading by what leaves at the top.** Fine for people who keep moving the page as they read. For those who read to the bottom and then move by uneven amounts, it came out up to 40% too fast in a simulation. The average of what left at the top and what came in at the bottom is within about 12% for both.
- **Re-anchoring on every size change.** Opening the bar under the text shortened the page and moved it by a line. A change of height alone now leaves scrolled text where it is.
- **Telling each layer by hand what covers it.** The progress bar knew about one thing above it and not about the auto-scroll controls, which sit in the same place in full screen. One click pressed both, and the book jumped to another chapter. `App::reader` now lists everything that floats once, from the bottom up, and each part only gets the mouse where nothing above it is. New floating parts go into that list.
- **A progress bar that is always there.** It took room from the text and got in the way of other controls. It now sits under the chapters, in a list that slides out at the left edge.
- **`*.pdb` in `.gitignore`.** Palm books share the extension with debug symbols, so three samples were never committed and only the build on GitHub noticed.
