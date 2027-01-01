<a id="readme-top"></a>

<!-- PROJECT SHIELDS -->
<div align="center">

[![Contributors][contributors-shield]][contributors-url]
[![Forks][forks-shield]][forks-url]
[![Stargazers][stars-shield]][stars-url]
[![Issues][issues-shield]][issues-url]
[![MIT License][license-shield]][license-url]
[![Latest Release][release-shield]][release-url]

</div>

<!-- PROJECT LOGO -->
<br />
<div align="center">
  <img src="assets/icon.svg" alt="" width="80" height="80">
  <h3 align="center">Quire</h3>

  <p align="center">
    A native Windows reader for EPUB, Kindle, PDF, comics and documents that can also read them aloud.
    <br />
    <a href="https://github.com/teddycitrus/quire"><strong>Explore the docs »</strong></a>
    <br />
    <br />
    <a href="https://github.com/teddycitrus/quire/releases/latest/download/quire.exe"><strong>Download for Windows »</strong></a>
    &middot;
    <a href="https://github.com/teddycitrus/quire/issues/new?labels=bug">Report Bug</a>
    &middot;
    <a href="https://github.com/teddycitrus/quire/issues/new?labels=enhancement">Request Feature</a>
  </p>
</div>

<!-- TABLE OF CONTENTS -->
<details>
  <summary>Table of Contents</summary>
  <ol>
    <li>
      <a href="#about-the-project">About The Project</a>
      <ul>
        <li><a href="#formats">Formats</a></li>
        <li><a href="#speed">Speed</a></li>
        <li><a href="#built-with">Built With</a></li>
      </ul>
    </li>
    <li><a href="#architecture">Architecture</a></li>
    <li>
      <a href="#getting-started">Getting Started</a>
      <ul>
        <li><a href="#prerequisites">Prerequisites</a></li>
        <li><a href="#installation">Installation</a></li>
        <li><a href="#building-from-source">Building From Source</a></li>
      </ul>
    </li>
    <li>
      <a href="#usage">Usage</a>
      <ul>
        <li><a href="#keyboard">Keyboard</a></li>
        <li><a href="#your-pace">Your Pace</a></li>
        <li><a href="#listening">Listening</a></li>
        <li><a href="#where-things-are-kept">Where Things Are Kept</a></li>
      </ul>
    </li>
    <li><a href="#testing">Testing</a></li>
    <li><a href="#roadmap">Roadmap</a></li>
    <li><a href="#contributing">Contributing</a></li>
    <li><a href="#license">License</a></li>
    <li><a href="#contact">Contact</a></li>
  </ol>
</details>

<!-- ABOUT THE PROJECT -->
## About The Project

<img width="800" alt="Quire demo: opening a book from the library, trying a theme, switching to night and auto-scrolling in steps" src="docs/demo.gif" />

Windows has no built-in way to open most e-books. Quire opens them all in one
small program: a single 4 MB file with no installer, no account and no
telemetry. It is compiled machine code that draws text with DirectWrite and
Direct2D. There is no browser inside.

* **Your page, your way.** Any installed font, size, weight, line and paragraph
  spacing, indents, letter spacing, column width, alignment and hyphenation.
* **Day and night.** Each has its own theme, brightness, contrast and warmth.
  Press D to switch, or let it follow Windows or the clock. Seven themes, plus
  your own colours.
* **Scroll or turn pages**, with two pages side by side on wide windows.
* **Auto-scroll, smooth or in steps.** Smooth glides at a speed set in words per
  minute. Steps keeps the page still, then jumps four lines, half a screen or a
  full one.
* **Learns your pace.** Read a book by yourself for a few minutes and Quire sets
  both kinds of auto-scroll to your speed, then tells you.
* **Read aloud** with every word highlighted, using Windows voices, natural
  voices that run on your PC, or your own ElevenLabs key.
* **Nothing but the text on screen.** Rest the mouse at the left edge for half a
  second and the chapters slide out. Move away and they are gone.
* **Find** ignores case, accents and curly quotes.
* **A library** with covers, progress and bookmarks. Books keep their place even
  after the file is moved or renamed.
* **Every key can be changed**, and everything works without a mouse.

| | |
| --- | --- |
| ![Library](docs/library.png) | ![Text settings](docs/text.png) |
| ![Night theme](docs/theme.png) | ![Auto-scroll in steps](docs/steps.png) |

<p align="right">(<a href="#readme-top">back to top</a>)</p>

### Formats

| Kind | Files |
| --- | --- |
| E-books | EPUB 2 and 3, KEPUB, MOBI, PRC, AZW, AZW3 (KF8), FB2, FB2.ZIP, FBZ |
| Older e-books | PalmDoc and zTXT PDB, eReader PDB, PML, PMLZ, TCR, HTMLZ, TXTZ |
| Pages | PDF as original pages or as flowing text |
| Comics | CBZ, CBR, CB7, CBT, single pictures |
| Documents | DOCX, ODT, RTF, HTML, MHTML, Markdown, plain text |

The contents of a file decide how it is read, so a wrong extension does not
matter, and one book inside a zip opens like the book itself. Plain text files get their paragraphs and chapters back even when every
line was wrapped by hand.

Books with copy protection (DRM) cannot be opened, and Quire says so. LIT, LRF,
CHM, DjVu and old DOC files are recognised but not supported.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

### Speed

Measured on a laptop with an Intel Core Ultra 7 258V at 2880 x 1800.

| | |
| --- | --- |
| Start with a book open and drawn | about 0.2 s |
| Load War and Peace (3.2 million characters) | 20 to 30 ms |
| Change the font size, any book | 3 to 5 ms |
| Draw a frame while scrolling | 0.3 to 0.6 ms |
| CPU use while a page is open | 0 |
| CPU use while auto-scrolling | under 1% of one core |
| Memory with a novel open | about 55 MB |

`cargo run --release --example bench -- FILE` repeats the measurements for any
book.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

### Built With

* [![Rust][Rust-badge]][Rust-url]
* [![Windows][Windows-badge]][Windows-url]
* [![DirectWrite][DirectWrite-badge]][DirectWrite-url]
* [![Direct2D][Direct2D-badge]][Direct2D-url]
* [![sherpa-onnx][sherpa-badge]][sherpa-url]
* [![ElevenLabs][ElevenLabs-badge]][ElevenLabs-url]

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- ARCHITECTURE -->
## Architecture

Quire is one process. Every format is converted into the same compact document:
one UTF-16 text buffer plus flat arrays of blocks and styled spans. Everything
after that (layout, search, speech, bookmarks) works on text offsets and does
not know which format a book came from.

```mermaid
flowchart LR
  File([Book file])
  subgraph Load["Loader thread"]
    Detect["formats<br/><sub>detects by content</sub>"]
    Parse["html + css<br/><sub>markup to blocks</sub>"]
  end
  Doc["Doc<br/><sub>text, blocks, spans, contents</sub>"]
  subgraph UI["UI thread"]
    App["app + screens<br/><sub>state, input, panels</sub>"]
    View["view<br/><sub>visible blocks, pages</sub>"]
    Type["text<br/><sub>DirectWrite, one block at a time</sub>"]
    Gfx["gfx<br/><sub>Direct2D, swapchain</sub>"]
  end
  Pics["pics<br/><sub>2 worker threads</sub>"]
  Store[("JSON files<br/><sub>settings, library</sub>")]

  File -- "bytes" --> Detect
  Detect --> Parse
  Detect -. "text, RTF, DOCX, ODT" .-> Doc
  Parse --> Doc
  Doc --> View
  App -- "scroll, turn, look" --> View
  View -- "blocks near the screen" --> Type
  Type -- "layouts" --> View
  View --> Gfx
  View -- "picture and size" --> Pics
  Pics -- "decoded pixels" --> Gfx
  App <--> Store
```

Rules that keep it fast at any book size:

1. Only blocks near the screen are ever laid out. The total height of a book is
   never calculated, so nothing depends on its length.
2. A position is a text offset. Changing the font or the window size lays out
   one screen again and lands on the same words.
3. The window is redrawn only when something changed. With nothing moving, the
   process sleeps until Windows sends a message.
4. Pictures are decoded at the size they are shown, on other threads, and kept
   within a 96 MB budget.
5. Files are saved from a background thread through a temporary file and a
   rename, so a crash cannot leave half a library behind.

Reading aloud runs beside this. One thread makes audio a few sentences ahead and
one plays it.

```mermaid
sequenceDiagram
  participant R as Reader
  participant U as UI thread
  participant W as speech worker
  participant E as Voice engine
  participant P as audio thread
  R->>U: Listen
  U->>U: cut text into sentences from the current page
  U->>W: next sentences, up to 25 s ahead (2 for ElevenLabs)
  W->>E: Windows, Supertonic or ElevenLabs
  E-->>W: audio, with word times when available
  W-->>U: clip
  U->>P: queue clip
  P->>P: change speed without changing pitch
  P-->>U: position being heard
  U-->>R: highlight sentence and word, keep it on screen
  Note over W,E: ElevenLabs clips are cached on disk, so no sentence is paid for twice
  Note over W,P: 45 s after the last sentence the voice model is unloaded
```

Limits and safety:

* Book files are untrusted. Counts and sizes inside them are limited by the data
  that is really there, and a loader that fails shows a message instead of
  closing the app.
* Pictures referenced by HTML and Markdown files are read from local folders
  only. Books cannot load anything from the network.
* The natural voices are downloaded only on request, from pinned addresses, and
  checked against SHA-256 before they are used.
* An ElevenLabs key is stored in Windows Credential Manager, never in a file.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- GETTING STARTED -->
## Getting Started

### Prerequisites

* Windows 11, or Windows 10 version 1809 or later, 64-bit. Development and
  testing happen on Windows 11.

### Installation

1. Download [quire.exe](https://github.com/teddycitrus/quire/releases/latest/download/quire.exe) and open it.
2. Drop a book on the window, or choose **Open a book**. Dropping a folder adds
   every book in it to the library.
3. To have Quire in the Start menu and under **Open with**, turn on **Add to
   Start menu and Open with** in Settings (F1). It copies itself to your user
   folder and does not need administrator rights. The same switch removes it.

The program is not signed, so Windows may show a blue SmartScreen window the
first time. Choose **More info**, then **Run anyway**.

For a portable copy, create a folder named `data` next to `quire.exe`.
Everything is then kept there.

### Building From Source

Install [Rust](https://rustup.rs) and the C++ build tools for Visual Studio,
then:

```sh
git clone https://github.com/teddycitrus/quire.git
cd quire
cargo build --release
```

The program is `target/release/quire.exe`. It depends on nothing outside
Windows.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- USAGE -->
## Usage

Click the outer edges of a page to turn it, drag to select text, and right-click
for copying, searching or listening from that point. Hold Ctrl and turn the wheel
to change the text size.

Rest the mouse at the left edge to bring out the chapters, with how far you are
and a line to drag through the book. **Contents** keeps them open beside the text.

### Keyboard

| Keys | Action |
| --- | --- |
| Right, Page Down, Space | Next page |
| Left, Page Up, Shift+Space | Previous page |
| Ctrl+Right, Ctrl+Left | Next or previous chapter |
| Alt+Left, Backspace | Back to where you were |
| C, B, T | Contents, bookmark, text settings |
| D | Switch between day and night |
| Shift+T, Shift+D | Theme and brightness, next theme |
| Ctrl+F, F3 | Find, next result |
| V | Switch between scrolling and pages |
| A | Auto-scroll |
| S | Next block |
| L | Listen |
| `,` and `.` | Previous or next sentence |
| `-` and `=` | Slower or faster scrolling or speech |
| Ctrl+- and Ctrl+= | Text size |
| `[` and `]` | Column width |
| F11, F | Full screen |

All of them can be changed in Settings: click an action, then press a key.

### Your Pace

Open a book and read, moving through it however you like. After two to five
minutes a message says that auto-scroll matches your pace, with a button to try
it. Breaks, jumping around and leafing through are left out. Only the resulting
speed is stored, in the settings file on your PC.

From then on the pace is yours to change with the slider or with `-` and `=`.
**Learn pace** in the auto-scroll bar measures it again. PDF pages and comics are
pictures, so reading those is not measured.

### Listening

![Quire reading a book aloud](docs/listen.png)

| Voice | Cost | Setup |
| --- | --- | --- |
| Windows | Free | None |
| Natural ([Supertonic 3](https://huggingface.co/Supertone/supertonic-3), 31 languages) | Free, runs on the CPU | 130 MB download from the Listen panel |
| ElevenLabs | About $0.05 or $0.10 per 1,000 characters | Your API key |

A novel of 500,000 characters costs roughly $25 with the cheaper ElevenLabs
model and $50 with the richer one. The panel shows an estimate for the rest of
the open book. Only two sentences are made ahead of time, and finished audio is
kept on disk (up to 1 GB), so going back is free.

Quire also picks up a key from the `ELEVENLABS_API_KEY` environment variable.

PDF pages are pictures, so Listen and Find switch a PDF to its text. Text
settings switches it back.

### Where Things Are Kept

| Folder | Contents |
| --- | --- |
| `%APPDATA%\Quire` | Settings, library, reading positions, bookmarks |
| `%LOCALAPPDATA%\Quire` | Covers, natural voices, cached speech |

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- TESTING -->
## Testing

```sh
cargo test --release
```

`tests/samples` holds one small book in every supported format. The tests check
that each one keeps its text, that turning pages never skips or repeats a line,
that damaged files cannot crash or hang a parser, and that random input cannot
break the app. Two variables make them work harder:

```sh
QUIRE_FUZZ=700 QUIRE_SEED=2 cargo test --release --test formats broken
QUIRE_MONKEY=15000 QUIRE_SEED=2 cargo test --release --test reading random
```

`examples/drive.rs` runs the whole app without a window from a script and saves
screenshots. Read `mistakes.md` before trying a new approach to something.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- ROADMAP -->
## Roadmap

- [ ] Highlights and notes
- [ ] Screen reader support for the controls
- [ ] CHM and DjVu
- [ ] Signed releases and a winget package

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- CONTRIBUTING -->
## Contributing

Contributions are welcome. Fork the repo, create a feature branch, and open a
pull request.

```sh
git checkout -b feature/your-feature
git commit -m "Add your feature"
git push origin feature/your-feature
```

Please run `cargo fmt`, `cargo clippy --all-targets` and `cargo test --release`
first. A new format needs a sample in `tests/samples`.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- LICENSE -->
## License

Distributed under the MIT License. See `LICENSE` for more information.

The hyphenation patterns in `assets/hyphen` come from the
[hyph-utf8](https://github.com/hyphenation/tex-hyphen) project and keep their own
licences, listed in `assets/hyphen/LICENSES.txt`.

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- CONTACT -->
## Contact

Project Link: [https://github.com/teddycitrus/quire](https://github.com/teddycitrus/quire)

<p align="right">(<a href="#readme-top">back to top</a>)</p>

<!-- MARKDOWN LINKS & BADGES -->
[contributors-shield]: https://img.shields.io/github/contributors/teddycitrus/quire.svg?style=for-the-badge
[contributors-url]: https://github.com/teddycitrus/quire/graphs/contributors
[forks-shield]: https://img.shields.io/github/forks/teddycitrus/quire.svg?style=for-the-badge
[forks-url]: https://github.com/teddycitrus/quire/network/members
[stars-shield]: https://img.shields.io/github/stars/teddycitrus/quire.svg?style=for-the-badge
[stars-url]: https://github.com/teddycitrus/quire/stargazers
[issues-shield]: https://img.shields.io/github/issues/teddycitrus/quire.svg?style=for-the-badge
[issues-url]: https://github.com/teddycitrus/quire/issues
[license-shield]: https://img.shields.io/github/license/teddycitrus/quire.svg?style=for-the-badge
[license-url]: https://github.com/teddycitrus/quire/blob/main/LICENSE
[release-shield]: https://img.shields.io/github/v/release/teddycitrus/quire.svg?style=for-the-badge
[release-url]: https://github.com/teddycitrus/quire/releases/latest
[Rust-badge]: https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white
[Rust-url]: https://www.rust-lang.org/
[Windows-badge]: https://img.shields.io/badge/Win32-0078D4?style=for-the-badge
[Windows-url]: https://learn.microsoft.com/windows/win32/
[DirectWrite-badge]: https://img.shields.io/badge/DirectWrite-5C2D91?style=for-the-badge
[DirectWrite-url]: https://learn.microsoft.com/windows/win32/directwrite/direct-write-portal
[Direct2D-badge]: https://img.shields.io/badge/Direct2D-5C2D91?style=for-the-badge
[Direct2D-url]: https://learn.microsoft.com/windows/win32/direct2d/direct2d-portal
[sherpa-badge]: https://img.shields.io/badge/sherpa--onnx-2E7D32?style=for-the-badge
[sherpa-url]: https://github.com/k2-fsa/sherpa-onnx
[ElevenLabs-badge]: https://img.shields.io/badge/ElevenLabs-000000?style=for-the-badge&logo=elevenlabs&logoColor=white
[ElevenLabs-url]: https://elevenlabs.io/
