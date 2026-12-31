# Third-party notices

Ryze itself is under the GNU Affero General Public License, version 3 (see `LICENSE`). Its source code is at <https://github.com/ar-nadeem/ryze>.

Ryze contains code and pictures from the projects below, or was made after them.

| Project | Used for | Copyright |
| --- | --- | --- |
| [go2rtc](https://github.com/AlexxIT/go2rtc) | `p2p/` is in large part a Rust version of its packages `pkg/tutk` and `pkg/wyze` | Copyright (c) 2022 Alexey Khit |
| [wyzecam](https://github.com/kroo/wyzecam) | Login and commands of the cameras in `p2p/` | Copyright (c) 2021 kroo |
| [Pion DTLS](https://github.com/pion/dtls) | The model for `p2p/src/tutk/dtls` | Copyright (c) 2026 The Pion community <https://pion.ly> |
| [Phosphor Icons](https://github.com/phosphor-icons/core) | The icons | Copyright (c) 2023 Phosphor Icons |

All four are under the MIT License:

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Under other licences

- **[docker-wyze-bridge](https://github.com/mrlt8/docker-wyze-bridge)** is under the GNU Affero General Public License, version 3. The camera settings in `p2p/src/wyze/control.rs` follow its list of commands. The licence text is in `LICENSE`.
- **FFmpeg** 8.1.4 is included as a separate program, under the LGPL 2.1 or later. `tools/build-ffmpeg.sh` has the exact source and build options.
- **Bricolage Grotesque, Figtree and Geist Mono** are under the SIL Open Font License. The texts are in `ui/static/fonts`.
- **Rust libraries** are listed in the `Cargo.toml` files, each under its own licence.
