# Changelog

## 1.4.0

- Histories name the subagents and the files of each message, and what a session is doing right now. Every subagent has a history of its own
  (`agent_history`). Computers before 1.4 name none of this, and the history looks as before.
- `bau/android.sh` also runs on Windows in Git Bash.

## 1.3.0

- Usage: the limits of the Claude accounts and the tokens of all connected computers.
- Schedules, the limit of a session with continuing afterwards, and search in Claude's answers down to the message.
- `Term.answer` sends along which question was on the screen when the key was pressed. If the computer is asking something else by then, the
  answer comes back with `remote.errAsked`.
- The version number follows Werkbank from now on.

## 1.0.0

The first version, in both apps.

- Pairing by QR code or link with six digits, encrypted connections through the proxy, several computers at once.
- State of all computers with projects, sessions, histories, files, contacts and meetings, also when a computer is
  offline.
- Terminals that continue after an interruption without repeating or losing anything unnoticed. What did not arrive is
  reported.
- Tasks are submitted by the computer, which checks before pressing Enter whether Claude is asking something.
- Text pasted into a terminal arrives as if it had been pasted at the computer. `Term.runs_at_once` says how many of
  its lines the shell there would run at once, so that the apps can ask first.
- Files in both directions, media, and web apps from the computer in the browser of the phone.
- A demo with made-up data that needs no connection.
