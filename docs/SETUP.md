# Sus House — setup guide (Phase 1: cameras)

Everything runs on one server on the home network, which has two addresses:

| Who | Address | Example in this guide |
|---|---|---|
| Screens (Security laptop, TV) and the game master | the server's **LAN address**, port 8740 | `http://192.0.2.10:8740` |
| Players' own phones (from Phase 2) | the **public address**, https through a tunnel | `https://game.example` |

Put your own addresses in their place. The screens and the camera phones must be on the house
Wi-Fi/LAN. The public address never shows the cameras, the screens or the GM console.

If a screen opens the server by a name instead of its IP address, list that name in
`AUI_ALLOWED_HOSTS` in `.env` (without `http://` and port). Otherwise the server refuses the page's
requests with "bad origin".

## 1. Deploy

**On your PC:** Python with `paramiko` (`check_deploy.py` also needs `PyYAML`).
**On the server:** Docker with the compose plugin and BuildKit, and a login that may use `sudo`.

1. Connect once by hand, `ssh deploy@192.0.2.10`, and accept the server's host key. The script
   refuses a server that is not in your `known_hosts`.
2. Create `.runtime/server-access.json` in the repo's folder. The password is used for the login
   and for `sudo`. Git ignores this file: never commit it.

   ```json
   {"host": "192.0.2.10", "port": 22, "user": "deploy", "password": "your-password"}
   ```
3. Copy `.env.example` to `.env` (also ignored by git) and fill it in. `AUI_LAN_CIDR` must be your
   real home network: only that range gets through the server's firewall. `AUI_VAPID_SUBJECT` is
   your contact for the push services (`mailto:admin@example.org` or an `https://` page). With it,
   Android phones that allow it get a push message for a kill and for a meeting; without it the
   game sends none. For these messages the server must reach the internet over https.
4. Run, in the repo's folder:

   ```powershell
   python scripts/deploy.py --dry-run   # lists what would be uploaded, no connection
   python scripts/deploy.py --check     # logs in and prints the server's name
   python scripts/deploy.py             # uploads the last commit and .env, builds, starts
   ```

The last command prints the build log, then the one-time code for the game master's first login
(`GM SETUP TOKEN: ...`, until a PIN is set), and the answer of the game's health check. Run it again
to update; the game's data is kept.

Before an update starts the new server, it stops the running one for a few seconds and saves a copy
of the game's data on the server, in `backups/data-<time>.tar` inside the game's folder (readable by
root only; the last five are kept, so after several updates in a row copy the one you want to keep
somewhere else). A newer server can change the database so that an older one no
longer opens it. To go back to an older version, first put the copy from before the update back.
Never copy an old database file over the one in use: the newer `-wal` file next to it would damage it.
So stop the game, empty the data volume, and unpack the copy into it. On the server, in the game's
folder:

```sh
sudo docker compose stop app
sudo ls -1t backups                  # the newest copy is on top
copy=data-20260101T000000Z.tar       # the one you want
sudo docker run --rm -u 0 -v amongus-irl_data:/data -v "$PWD/backups:/backups:ro" amongus-irl:local \
  sh -c 'tar -tf "/backups/$0" > /dev/null && find /data -mindepth 1 -delete && tar -xpf "/backups/$0" -C /data --strip-components=1 --numeric-owner' "$copy"
```

The command reads the copy once before it empties the volume, so a wrong name deletes nothing. Then
check out the older commit on your PC and run `python scripts/deploy.py`: it builds that version and
starts it. To keep the version and only go back to the older data, run `sudo docker compose start app`
instead.

Everything lands in `~/amongus-irl` on the server. To undo it, run there `sudo docker compose down`
(add `-v` to delete the game's data as well). If the `ufw` firewall is on, also remove its rule, with
your own range: `sudo ufw delete allow from 192.0.2.0/24 to any port 8740 proto tcp`.

## 2. Camera phones (DroidCam)

1. Install **"DroidCam Webcam & OBS Camera"** (Dev47Apps, free) from Google Play.
2. Open it once and allow **Camera** and **Notifications** (needed for streaming with the screen
   off).
3. Give each phone a **unique device name** (Settings → About phone → Device name), e.g.
   `CAM-HALL`, `CAM-KITCHEN`. The server tells phones apart by that name.
4. Battery: keep every camera phone **on a charger**, and set DroidCam's battery usage to
   **Unrestricted** (Settings → Apps → DroidCam → Battery). Otherwise Android may stop the stream.
5. Wi-Fi: connect to the house network; keep all devices on the same band if you can.
6. Mount the phone in **landscape**, pointing at the hallway/room. Leave the DroidCam app open on
   its main screen.
7. The free app streams 640×480, which is exactly what the panel uses. The flashlight blink (the
   "someone is watching" light) needs DroidCam Pro on that phone; the GM console shows
   "needs Pro" if it isn't available.
8. **One viewer per phone.** While the game runs, never open the DroidCam PC client or a browser
   on a camera phone's address — the phone would show "busy" for our server. The GM console
   warns "another app is connected to CAM n" if that happens. (House rule: connecting to a camera
   phone is cheating.)
9. Optional: in your router, give each camera phone a DHCP reservation. Not required —
   phones are found automatically even when their IP changes.

In the GM console → **Cameras**: the phones appear under *Known phones* once DroidCam is open.
Assign each to a slot (CAM 1–4) and type its room plate (e.g. `KITCHEN`). If a phone doesn't
show up, use **Add by IP** with the address DroidCam displays.

## 3. Screens

| Screen | Browser | Settings |
|---|---|---|
| Security station (laptop) | Chrome or Edge, kiosk mode: `chrome --kiosk http://192.0.2.10:8740/` | Power: never sleep while plugged in |
| Living-room TV (Android/Google TV) | **TV Bro** from Google Play | Engine: WebView · *Keep screen on*: ON · Home page: `http://192.0.2.10:8740` |
| This PC | any browser | GM console at `/gm`, optionally a spectator tab |

Avoid Puffin TV (it renders in the cloud and can't reach the LAN) and sideloaded Chrome on the TV.
If the TV stutters: GM console → Screens → set its **max fps** to 10 and turn on **low motion**;
last resort, plug the laptop into the TV via HDMI.

### Pairing a screen

1. GM console → **Screens** → **PAIR A SCREEN** (the pairing window stays open for 5 minutes).
2. On the screen, open `http://192.0.2.10:8740/` — a big 4-letter code appears.
3. In the GM console, find that code in the list and approve it as **Security** or **Spectator**.
4. The screen switches by itself. Tap **TAP TO START** once (unlocks sound and fullscreen).

Screens stay paired (browser cookie). To move a screen to another role, change its view in the
GM console; to unpair, **Revoke**.

## 4. Game master

- First start: open `http://192.0.2.10:8740/gm`, enter the **setup token** printed by the deploy
  (8 letters) and choose a **6–8 digit PIN**.
- Forgot the PIN: on the server, `sudo docker compose exec app /app/aui-server set-pin`
  (in `~/amongus-irl` on the server). It asks for the new PIN twice.
- **Never log in as GM on a kiosk screen** (Security laptop, TV). Use the PC or your own phone.
- Language (EN/HU), volume, cameras on/off and the flashlight blink are in the console sidebar.

## 5. Router

Recommended: a DHCP reservation for the server (**192.0.2.10**) so the address on every screen
stays valid.

## 6. Troubleshooting

| Symptom | Fix |
|---|---|
| A camera shows "busy" | Something else is connected to that phone (PC client, browser, another server). Close it. |
| Camera window shows static, then disappears | The phone lost Wi-Fi or DroidCam was closed/killed. Check the charger and battery setting. |
| A phone never appears | DroidCam not open, or on another network. Use *Add by IP*. |
| Screen says "Ask the game master to open pairing" | Open the pairing window in the GM console. |
| TV/laptop screen went black after a while | Enable *Keep screen on* (TV Bro) / disable sleep (laptop). |
