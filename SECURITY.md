# Security policy

## Reporting a vulnerability

Please report a vulnerability privately, through GitHub: open the
[Security tab](https://github.com/ittrail/werkbank-client-kern/security) of this repository and choose
**Report a vulnerability**. Only the maintainers see the report. Please do not open a public
issue for anything you believe can be exploited.

If you have no GitHub account, write to [office@ittrail.at](mailto:office@ittrail.at) instead.

A useful report says:

- the version you tested, or the commit when you built from source, and the operating system;
- which app and which phone, or which part of the core when you tested it directly;
- what runs on the other side: Werkbank with a window or the service, on which system and which version;
- what you did, what happened and what you expected.

Leave invitation links, access codes, keys and other people's data out of the report. You can
write in English or German.

## Which versions get fixes

The newest release. A fix ships as a new release, older ones get none. If you wish, the release
notes name you.

## What belongs here

The protocol on the side of the phone, pairing, the checks of everything that comes from the computer or the proxy, the
cache, and the local addresses for media and web apps. The apps have their own repositories; if you are not sure where something
belongs, report it here. Please report flaws in a library to its maintainers.

[docs/SCHNITTSTELLE.md](docs/SCHNITTSTELLE.md), section "Sicherheit" (German), says what the core protects and how.
`leitung/src/angriff.rs` and `kern/src/angriff.rs` contain attacks as tests. A new one that gets through is the
best report there is.

## Intended, not a finding

- **The built-in access code of the public proxy.** `Standard` in `leitung/src/ident.rs` is in every copy of
  Werkbank on purpose. It belongs to the public proxy run by IT-Trail GmbH and is not a secret.
  It opens no computer and decrypts nothing. It only allows the proxy to lock out old versions
  later by changing the code. The program never sends it to another proxy.
- **What the proxy sees.** It knows which device IDs are online from which IP address, who is
  connected to whom, when, and how much is transferred. It can refuse, delay or cut connections.
  Reading or changing content, posing as a device or undoing a pairing would be a finding.
- **The phone shows content from the paired computer.** What an agent or a web app there displays is content
  of that computer. Getting from there into the app, to other computers or to files on the phone is a finding.
- **Copies of files** that you open lie unencrypted in the cache of the app, protected by the phone. They are deleted as
  soon as one side ends the pairing.
