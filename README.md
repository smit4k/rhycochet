<h1>
  <img src="assets/logo/rhycochet.png" alt="rhycochet logo" align="right" height="80">
  <br>
  rhycochet
</h1>

rhycochet plays [Rhythia](https://store.steampowered.com/app/2250500/Rhythia/) maps with a dancing cursor, and can save them as videos. It looks like the game does, down to your own skin and settings if you want them. Inspired by [danser-go](https://github.com/Wieku/danser-go).

## Examples

<!-- Replace these with links to videos. -->

coming soon

## Running rhycochet

Download the newest binary from [releases](https://github.com/smit4k/rhycochet/releases), then open it and pick a map.

You need:

* Windows
* Rhythia, installed from Steam. Its textures and fonts are read from your copy of the game.
* [ffmpeg](https://ffmpeg.org/download.html), only if you want to record videos. Put it in your PATH or next to rhycochet.

Maps you have downloaded in Rhythia are listed automatically. You can also drop in `.sspm` and `.rhc` files.

It works from the command line too:

```sh
rhycochet play map.sspm --dance flower --cursor rainbow
rhycochet record map.sspm --resolution 1080 --fps 60 -o dance.mp4
rhycochet play map.sspm --speed 1.25 --mods mirror,ghost --start 0:30 --end 1:15
rhycochet play map.sspm --tag 2 --mirror 4
```

See [all command line settings](cli-settings.md) for every dance, cursor, mod and other option.

## Building rhycochet

Install [Rust](https://rustup.rs) 1.90 or newer, then run:

```sh
git clone https://github.com/smit4k/rhycochet.git
cd rhycochet
cargo build --release
```

The program is saved as `target/release/rhycochet.exe`.

## Credits

* [danser-go](https://github.com/Wieku/danser-go) by Sebastian Krajewski (Wieku), which the dances and the glowing cursor are based on
* [TechnoJo4](https://github.com/TechnoJo4), whose osu! fork the momentum dance comes from
* [Rhythia](https://www.rhythia.com), the game itself, and [its old version](https://github.com/Rhythia/sound-space-plus), which the mods are based on
* [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch), which changes the speed of songs without changing their pitch, and its [Rust port](https://github.com/SludgePhD/signalsmith-stretch-rust)
* [Geist](https://github.com/vercel/geist-font), the launcher's font, under the [SIL Open Font License](assets/fonts/OFL.txt)

rhycochet is licensed under the [GPL-3.0](LICENSE). It isn't affiliated with Rhythia.
