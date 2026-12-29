# horizon-nspire – Minecraft Java Edition (Horizon) on the TI-Nspire CX II

**horizon-nspire runs [Horizon](https://github.com/horizon-rust/horizon), a re-implementation of Minecraft Java
Edition 26.3 in Rust, on a TI-Nspire CX II graphing calculator** (Ndless). It is not a look-alike: it is Horizon's own
world generator, block and light engine, player physics, mobs, items, structures, menus and game rules, compiled for
the calculator's 396 MHz ARM9 and drawn by a new software renderer. The calculator has no GPU, no FPU and about
24 MB of RAM for the program and everything it loads.

<p align="center">
  <img src="docs/nspire/screenshots/title.png" width="320" alt="Title screen">
  <img src="docs/nspire/screenshots/gameplay-mobs.png" width="320" alt="A skeleton and a pig in a forest">
</p>
<p align="center">
  <img src="docs/nspire/screenshots/village.png" width="320" alt="A plains village">
  <img src="docs/nspire/screenshots/ender-dragon.png" width="320" alt="The ender dragon over the End's pillars">
</p>

> [!IMPORTANT]
> **This project was written with AI.** The port, the renderer, the memory work, the fixes and these docs were
> written by Anthropic's **Claude** (Claude Code), directed and tested by a human. It is an experiment in what an AI
> agent can build. Expect rough edges. Horizon itself was written by its human authors, see [Credits](#credits).

> [!NOTE]
> **No Minecraft files are included.** The game needs a data file (`hzport_data.tns`) made from Minecraft 26.3's own
> textures, models, language files and structures, which belong to Mojang and cannot be shared here. You make it
> yourself from a copy of the game you own, see [BUILD-NSPIRE.md](BUILD-NSPIRE.md).
> Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.

## Status

Everything below runs in [Firebird](https://github.com/nspire-emus/firebird) (a TI-Nspire emulator) with the
calculator build, at the calculator's own 320×240. Earlier builds were run on a real CX II; **this build has not been
tested on a real calculator yet.** A real calculator is slower than Firebird (about 1.5× in our measurements).

| Part | State |
|---|---|
| Endless worlds, Horizon's exact terrain generator | works (chunks made as you walk, saved per world) |
| Structures (villages, mineshafts, trial chambers, ruined portals, temples, shipwrecks, …) | works: Horizon's real structure code, loot, spawners, villagers |
| Mobs (90 types), breeding, taming, villager trading | works |
| Survival + creative, crafting, furnaces, chests, enchanting, anvils | works |
| The Nether (vanilla-exact terrain) and the End | works |
| The ender dragon fight, exit portal, dragon egg, End poem + credits | works (new) |
| Advancements, statistics, game rules, chat with vanilla commands | works |
| Frame generation | works (new, off by default) |
| Multiplayer over the USB cable (`hzbridge`) | **in development**: works with a simulated calculator, not yet on a real one |
| Sound | removed on purpose: the calculator has no audio output |

<p align="center">
  <img src="docs/nspire/screenshots/dragon-death.png" width="240" alt="The dragon dying">
  <img src="docs/nspire/screenshots/exit-portal-egg.png" width="240" alt="Exit portal and dragon egg">
  <img src="docs/nspire/screenshots/end-poem.png" width="240" alt="The End poem">
</p>
<p align="center">
  <img src="docs/nspire/screenshots/trading.png" width="240" alt="Villager trading">
  <img src="docs/nspire/screenshots/furnace.png" width="240" alt="Furnace">
  <img src="docs/nspire/screenshots/statistics.png" width="240" alt="Statistics">
</p>

## Frame generation

Optional (Video Settings → Frame Generation: **Off** / **Normal** / **Max**, Off by default). The world is drawn in
slices while every frame you see is the last finished picture **moved to where your camera is right now**: each pixel
is a point in the world (from its depth), turned and moved into the new view. Turning and walking therefore react on
every frame, not only on every drawn one. Holes that open up are filled from what was behind, the sky stays sky, the
hand, crosshair and HUD are always drawn fresh. Block faces are flat, so this is nearly exact for Minecraft.

<p align="center">
  <img src="docs/nspire/screenshots/framegen-compare.gif" width="720" alt="Off, Normal and Max side by side">
</p>

Same walk in Firebird (FPS counter in the corner):

| Mode | Time per shown frame | FPS counter | Different pictures per second while moving |
|---|---|---|---|
| Off | 60–77 ms | 18 | 15.2 |
| Normal | 44–50 ms | 22 | 15.7 |
| Max | ~36 ms | 26 | **18.7** |

Mobs, items and particles move at the rate of the full pictures. Generated pictures are compared with really drawn
ones on the PC: when turning they are 5–9 dB closer than repeating the old frame.

## Multiplayer (in development)

The calculator has no network, so a small program on the computer, **`hzbridge.exe`** (in `nspire/hzbridge`),
plays on a Minecraft 26.3 server for it and passes the world over the USB cable:

```
Minecraft 26.3 server  <-network->  hzbridge (computer)  <-USB cable->  Horizon on the calculator
```

- The bridge joins the server with Horizon's own network code, decodes the chunks (blocks, biomes, the server's
  light) and sends them compressed (~8 KB a chunk) to the calculator, with block changes, other players, mobs,
  chat and health. Your moves, digging, placing and chat go back to the server.
- On the calculator: title screen → **Multiplayer**. Other players are drawn with the player model, mobs with
  their real models. Nothing is saved on the calculator: the world is the server's.
- The calculator side uses its own polled USB driver (`nspire/rt/ndless_link.c`); every answer carries a checksum.
- **Servers with `online-mode=false` only** for now (your own server, LAN). Normal online servers need a Microsoft
  sign-in with an Azure app ID approved by Mojang, which this project doesn't have. It will never borrow another
  launcher's ID.
- Not done yet: inventory sync in survival, changing dimension.
- Design and protocol: [nspire/multiplayer/PLAN.md](nspire/multiplayer/PLAN.md), formats in
  `nspire/hzbridge/src/wire.rs`. `nspire/hzbridge/tools/fake_calc.py` is a simulated calculator for testing.

## Download and install

1. Install [Ndless](https://ndless.me) on your TI-Nspire CX II.
2. Download `hzport.tns` from the [Releases](../../releases) page.
3. Make `hzport_data.tns` from your own Minecraft 26.3 files ([BUILD-NSPIRE.md](BUILD-NSPIRE.md)).
4. Put **both** files in one folder (e.g. `Horizon`) on the calculator. Always use a program and data file made
   together: an old program with new data can crash.
5. Open `hzport.tns`. The first start unpacks the data (a progress bar; it needs about twice the data's size free).

Default keys:

| Keys | Action |
|---|---|
| arrows or W A S D | walk |
| 8 2 4 6 | look up / down / left / right (or slide on the touchpad) |
| space | jump (fly up in creative) · shift: sneak · ctrl: sprint |
| 7 / 9 | break / place (attack / use) |
| 1 / 3 | hotbar left / right |
| E | inventory · Q: drop · T or /: chat and commands |
| esc | pause menu / back · enter: select · tab: next field |

Options → Controls has Toggle Sneak, Toggle Sprint and Auto-Jump (all off by default).

## Settings for speed

All off or at the old behaviour by default: render resolution (160×120, 107×80, 80×60), render distance, smooth
lighting, fog, mobs and their distance, animated textures, the hand, block textures 8×8, ambient effects, particles,
menu image memory, frame generation. The program also borrows about 4 MB of unused OS memory ("RAM Boost") while
it runs and gives it back on exit.

<p align="center">
  <img src="docs/nspire/screenshots/video-settings.png" width="320" alt="Video settings">
  <img src="docs/nspire/screenshots/create-world.png" width="320" alt="Create world">
</p>

## Building

See **[BUILD-NSPIRE.md](BUILD-NSPIRE.md)**: Ubuntu or WSL, Rust nightly with a custom `armv5te-ndless` target, the
Ndless SDK, and the PC tool that turns Minecraft's files into the calculator's data packs.

## How it works (short)

- **Horizon's crates, made to fit**: the same code with its tables turned into "distinct rows + small index"
  form, packed binary data instead of JSON/NBT (`nspire_pack`), interned block states, streaming loaders. All
  35,723 block states are kept. The changes are in `crates/` and marked `nspire`.
- **`horizon-render-core` / `horizon-motion-core`**: the GPU-free and game-logic halves of Horizon's client,
  compiled in place from its own sources.
- **Software renderer** (`nspire/hzport/src/raster.rs`): integer camera transform, near-plane clipping, half-space
  triangles, 16-bit depth, affine texturing with cutout and blended water, Horizon's per-vertex light and tint, fog,
  entity models, and the frame generation warp.
- **Endless worlds on 24 MB**: chunks are generated and meshed as you walk and stored compactly; structures keep
  only their saved pieces and rebuild what reaches a chunk.
- **Rust std on Ndless** (`nspire/rt`, `nspire/targets`): a custom target reusing std's newlib layer, a patched
  libc, pthreads run synchronously, a timer-based clock.

## Credits

- **[Horizon](https://github.com/horizon-rust/horizon)** by Ludovic Marie and the Horizon contributors (MIT): the
  Minecraft Java Edition re-implementation this is built on. This repository is a fork; the `nspire/` folder and the
  `nspire` changes under `crates/` are the port. Their README is kept as [README-Horizon.md](README-Horizon.md).
- **[Ndless](https://ndless.me)** and **[Firebird](https://github.com/nspire-emus/firebird)**.
- **Port**: written by **Claude** (Anthropic), directed and tested by the repository owner.
- Minecraft is a trademark of Mojang. All game assets belong to Mojang and are not part of this repository.

License: MIT, like Horizon (see [LICENSE](LICENSE)).
