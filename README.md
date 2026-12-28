# cosmic-term
COSMIC terminal emulator, built using [alacritty\_terminal](https://docs.rs/alacritty_terminal) that is provided by the [alacritty](https://github.com/alacritty/alacritty) project. `cosmic-term` provides bidirectional rendering and ligatures with a custom renderer based on [cosmic-text](https://github.com/pop-os/cosmic-text).

The `wgpu` feature, enabled by default, supports GPU rendering using `glyphon`
and `wgpu`. If `wgpu` is not enabled or fails to initialize, then rendering falls
back to using `softbuffer` and `tiny-skia`.

## Building

This port is built on [GPUI](https://github.com/DM-CA-AI-Agent/gpui). It depends on `cosmic-gpui` by path, so build it from inside a checkout of `cosmic-epoch-gpui`:

```sh
git clone --recurse-submodules https://github.com/DM-CA-AI-Agent/cosmic-epoch-gpui
cd cosmic-epoch-gpui/cosmic-term
just build-release
```

## Color Schemes

Custom color schemes can be imported from the `View -> Color schemes...` menu item.
You can find templates for color schemes in the [color-schemes](color-schemes) folder.
