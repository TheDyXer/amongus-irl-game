# Sus House: test with real phones

What a computer cannot check: real cameras, vibration, locked phones, paper. Plan about an hour.
Tick a step when it does what "You should see" says. If not, write down the step, the phone and
what you saw.

## Before you start

You need an **iPhone** (Safari), an **Android phone** (Chrome), the TV, one more screen for the
emergency button, a laptop or tablet for the game master, and a printer. A game needs at least four
players: use two more phones, or two different browsers on a PC, as players 3 and 4.

- The players' phones open the **public https address**, never the server's address at home.
  Without https there is no camera and no alert.
- The TV, the emergency screen and the game master use the server's address at home. The game
  master's page is called the **console** below.
- The TV must show the lobby with a code to scan. If it does not, do step 8.2 first.
- Alerts work only if the push contact was filled in when the server was set up.
- In the console, open **Live game**. For the test set **Saboteurs 1**, **Kill cooldown 10 s**, both
  **Kill delays 10 s**, **Walking time 20 s**, **Discussion 30 s**, **Voting 60 s**.

In every round the game master sees who the Saboteur is. If the wrong phone got the role, press
**New lobby** and **Start game** again: names and badges stay.

## 1. The game master's PIN

- [ ] 1.1 Log in to the console on the laptop, and on a phone.
      *You should see:* the console. The browser does **not** offer to save the PIN, on either.
- [ ] 1.2 Log out and tap into the PIN field again.
      *You should see:* no old PIN is suggested.

## 2. Paper

- [ ] 2.1 In the console: **Print sheets**, **Open** next to "Badge sheet", **Print**. Use A4, scale 100 %, no headers or footers.
      *You should see:* 4 pages with 15 badges. Each badge is 8 × 10 cm (measure one) and nothing of
      it is cut off.
- [ ] 2.2 **Back**, **Open** next to "House rules", **Print**.
      *You should see:* 1 page.
- [ ] 2.3 Cut out four badges.

## 3. Joining

- [ ] 3.1 iPhone: point the camera app at the code on the TV, from where people will stand.
      *You should see:* the join page opens and already knows the game code.
- [ ] 3.2 Join as MAX. Lock and unlock the phone.
      *You should see:* MAX on the TV, and the lobby on the phone again after unlocking.
- [ ] 3.3 Android: join the same way, with an emoji in the name, for example ZOE 🦊.
      *You should see:* the emoji on both phones, in the console and **on the TV**. An empty box on
      the TV means that the TV has no emoji: write that down, the game works anyway.
- [ ] 3.4 Join with players 3 and 4.
      *You should see:* four players on the TV, and "1 saboteur this round" at the bottom.
- [ ] 3.5 Android: tap **Allow** on the "Get an alert" card, and allow it in the browser too.
      *You should see:* the card goes away, and the console shows "push on" for that player once
      the game runs. The iPhone shows no such card; that is right.

- [ ] 3.6 In one more browser (a private window will do), join as a fifth player and pick a colour that
      somebody has. Tap **Join**.
      *You should see:* a note that the colour is taken. All taken colours are faded and crossed out,
      and a free one is picked already. **Join** works now.
- [ ] 3.7 In the console, press **Kick** next to the fifth player, then **Really?**.
      *You should see:* that browser shows the join page, with a note that you are no longer in the
      game on this phone. The TV shows four players again.

## 4. Badges

- [ ] 4.1 iPhone: tap **Scan**, allow the camera, and hold a **printed** badge about 1 m away.
      *You should see:* the back camera's picture. The code is read by itself, and the phone says
      "Badge .. is yours". If it does not read from 1 m, write down from how far it does.
- [ ] 4.2 The same with the Android phone and another badge.
- [ ] 4.3 Android: scan the iPhone's badge.
      *You should see:* "Badge .. is taken", with MAX's name.
- [ ] 4.4 While the scanner is open, use the phone's back gesture or back button.
      *You should see:* write down what happens. Best is that only the scanner closes; opening the
      game's address again must always bring you back.
- [ ] 4.5 Android: leave the game open in the browser. With the phone's **own camera app**, point at
      the third badge you cut out and open the link.
      *You should see:* a second tab with the game, and "Badge .. is yours". The first tab says
      "Opened somewhere else"; **Reload** there makes it the active one again.
      Scanning a free badge makes it that player's badge. So from now on the third badge is the
      Android phone's, and the one it had before is free again.
- [ ] 4.6 Give players 3 and 4 the two free badges (they scan them, or the game master picks the
      numbers in the console).

## 5. Killed with the phone locked

Start the game. Wait until the Saboteur's phone says "Kill ready".

- [ ] 5.1 **Android with alerts.** Lock the phone. The Saboteur scans its badge.
      *You should see:* nothing for about 10 seconds, then an alert "You were killed" on the locked
      phone, with a buzz. Tapping it opens the game on "You were killed".
- [ ] 5.2 Tap **I understand**.
      *You should see:* "You are dead", and that you stay down until your body is reported.
- [ ] 5.3 New lobby, start again. **iPhone, without alerts.** Lock it; the Saboteur scans its badge.
      *You should see:* nothing on the locked phone. After about 10 seconds unlock it: "You were
      killed".
- [ ] 5.4 New lobby, start again. Kill the Android phone while it is **unlocked** and shows the game.
      *You should hear and feel:* nothing at the scan itself. About 10 seconds later a sound and a
      vibration. (With the game's normal settings it is 10 to 20 seconds after the scan, each time a
      little different.) An iPhone does not vibrate; that is right.

## 6. Meetings

- [ ] 6.1 After a kill, a living player scans the badge of the dead one.
      *You should see:* "Body found!" on every phone and on the TV, and a countdown. Locked Android
      phones with alerts get "Meeting called".
- [ ] 6.2 In the voting, tap a player, then the green tick.
      *You should see:* "You voted for ..". Other players can no longer be picked: a vote is final.
- [ ] 6.3 Vote with everybody.
      *You should see:* the voting ends at once, then who voted for whom, then who is out.
- [ ] 6.4 Pair the emergency screen. Open the server's address at home on it. In the console:
      **Setup**, **Screens**, **Pair a screen**.
      *You should see:* four letters on the screen, and the same four in the console. Press
      **Emergency**, then tap the screen once: it shows the big emergency button.
- [ ] 6.5 New lobby, start again. On the emergency screen press the big button (it works after its
      30 seconds) and tap your name.
      *You should see:* "Meeting called!" everywhere, with your name.
- [ ] 6.6 Lock one phone during "Go to the meeting spot" and unlock it when the voting has started.
      *You should see:* the voting, with the right time left, within a few seconds. No old screen,
      and no need to reload.
- [ ] 6.7 Play until one side wins.
      *You should see:* Victory or Defeat on every phone, and on the TV who won and why.

## 7. Moving to another phone

- [ ] 7.1 In the console, press **Move phone** next to a player. Scan the code with another phone's
      camera app.
      *You should see:* the new phone goes on as that player. The old one shows the join page,
      with a note that you are no longer in the game on this phone. The window in the console closes
      by itself.
- [ ] 7.2 Open the same link once more (the new phone's camera app may still offer it, or use the
      browser's history).
      *You should see:* no second move. The game opens, and you are still the same player.
- [ ] 7.3 Open the used link on a phone or in a browser that is not in the game.
      *You should see:* the join page. It says that the link has been used or is too old.

## 8. Screens

- [ ] 8.1 Console, **Setup**, **Screens**: open the TV's row, press **Revoke**, then **Really
      revoke?**.
      *You should see:* the TV goes back to the pairing page.
- [ ] 8.2 In the same place press **Pair a screen**. (For a TV that was never paired: open the
      server's address at home on it first.)
      *You should see:* four letters on the TV, and the same four in the console. Press
      **Spectator**: after one tap on the TV the game is back.

## Afterwards

Set the game settings back to what you want to play with: they stay as they are now.
