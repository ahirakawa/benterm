# Built-in themes

The themes of `theme` in `[ui]`, `[light]` and `[dark]` are defined in
`src/builtin_themes.rs`. Each is the terminal colors of the official port
named below, copied as they are unless this file says otherwise. The rest of
the palette (panels, borders, dim texts, accent and the colors of states) is
made from those colors by the code of `benterm theme import`, and is not
part of the port.

Only ports whose license text could be read in their own repository, and
whose license is MIT or looser, are included. Gruvbox is left out: its
repository has no license file. Nord is left out: the copyright notice of
its license, which copies must keep, holds an email address.

| Name | Appearance | Source | License |
| --- | --- | --- | --- |
| `dracula` | dark | https://github.com/dracula/ghostty, file `dracula` | MIT |
| `catppuccin-mocha` | dark | https://github.com/catppuccin/ghostty, file `themes/catppuccin-mocha.conf` | MIT |
| `catppuccin-macchiato` | dark | https://github.com/catppuccin/ghostty, file `themes/catppuccin-macchiato.conf` | MIT |
| `solarized-dark` | dark | https://github.com/altercation/solarized, file `xresources/solarized` | MIT |
| `catppuccin-latte` | light | https://github.com/catppuccin/ghostty, file `themes/catppuccin-latte.conf` | MIT |
| `solarized-light` | light | https://github.com/altercation/solarized, file `xresources/solarized`, its light block | MIT |

## Changes

- `solarized-light`: the foreground is base01 (`#586e75`) in place of
  base00 (`#657b83`), which has a contrast of 4.1 on the background, under
  the 4.5 that WCAG AA asks of body text.
- `solarized-dark` and `solarized-light`: the file sets no cursor text and
  no selection color, so those follow the palette, as in a file without them.

## Licenses

### Dracula (dracula/ghostty)

```text
MIT License

Copyright (c) 2023 Dracula Theme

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

### Catppuccin (catppuccin/ghostty)

```text
MIT License

Copyright (c) 2021 Catppuccin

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

### Solarized (altercation/solarized)

```text
Copyright (c) 2011 Ethan Schoonover

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

```
