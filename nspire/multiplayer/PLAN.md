# Multiplayer for the Horizon calculator port

The calculator has no network, so the laptop does the networking over the USB cable.

```
Minecraft 26.3 server  <-TCP->  hzbridge (laptop)  <-USB->  hzport.tns (calc)
```

## Who does what

**hzbridge (laptop, Rust, built from Horizon's own crates)**
- Joins the server with `horizon-protocol`, using the same flow as `horizon-bots`: handshake, login, configuration, play, keep-alive, compression and encryption.
- Turns server chunks into exactly the records the calc already streams from `meshes.tns` and `chunks.tns`. It lights and meshes them with Horizon's real `Mesher` (the same code `scene::prepare` runs), so the calc never has to mesh a whole chunk.
  - Block state ids match, because Horizon is 26.3.
- Forwards to the calc in a compact form:
  - block changes
  - entities (players, mobs, items)
  - chat
  - health, food and inventory
  - time and weather
- Sends the calc's movement, digging, placing, hotbar, chat and inventory clicks to the server.

**hzport.tns (calc)**
- Title screen: the Multiplayer button (inactive today) opens a server list: the address, plus a name for offline-mode servers.
- A "network world" mode:
  - The Streamer takes chunk and mesh records from the link instead of from files.
  - Edits go to the server and come back as block updates, applied with `BlockModels::mend` and lighting.
  - Other players are drawn with the mob renderer.
  - The chat screen sends and receives.
- USB: the polled FOTG210 driver from nspire-remote/nspire-web, which works on the real calc, using the pull protocol (the calc asks, the laptop answers once).

## Accounts

| Server | What you need |
|---|---|
| `online-mode=false` (your own, LAN, "cracked") | just a name, works straight away |
| normal online servers | a Microsoft sign-in with an Azure app ID that Mojang approved (see below) |

For online servers, hzbridge will contain Horizon's launcher sign-in (device code: you open microsoft.com/link and sign in yourself; the bridge never sees your password). Horizon's rules (`docs/microsoft-account.md`) forbid borrowing another launcher's app ID. The ID has to come from an Azure app you register yourself (free), which Mojang must approve with their review form (takes days to weeks). The bridge reads it from `HORIZON_MSA_CLIENT_ID`.

## Milestones

1. Laptop only: hzbridge joins a local 26.3 server, receives chunks and writes calc records. hzport-pc renders the server's world.
2. USB link in hzport plus the bridge: the real calc walks around the server world.
3. Two-way play: digging/placing, other players, chat, inventory, health, respawn.
4. Microsoft sign-in in the bridge (needs your approved app ID).
