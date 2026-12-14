# Directory without gossip - release notes (draft, 2026-12-14)

Text for the notes of the POM release that ships the directory without
periodic republishing (spec
`docs/superpowers/specs/2026-12-13-directory-without-gossip-design.md`,
phases 1 to 4). **This release breaks compatibility with earlier builds**:
read "Update every machine together" first.

## Update every machine together

This release speaks network protocol 3; earlier builds speak protocol 2.
Protocol 2 machines only listen for announces on a gossip topic every
network shared. That topic is gone, so the two cannot hear each other. They
refuse each other cleanly, as they did at the last protocol change:

- a node does not admit a peer on another protocol and lists it on
  **Participants** under "Machines on another release";
- a network refuses a join request from another protocol before any admin
  decides (`incompatible_protocol`);
- **POM Cloud** greys out a network on another protocol, with no join
  button.

Update the admins and their members in the same window. A machine left on
the earlier release keeps running its own network but drops out of the
updated one until it updates.

## Less traffic, and no topic shared by every network

- A machine announces itself when something changes, and otherwise at
  least every 15 s instead of every 5 s. While its admin's membership feed
  is live, the interval is 45 s.
- Announces go straight to whoever needs them. An admin sends its announce
  to the members it knows. Any other member sends its announce to its admins
  only. Nothing goes through a topic that every POM network on the internet
  shared.
- The admins push the member directory over the membership feed, filtered
  by need to know. A member learns the machines it works with from its
  admins, not from the other members.

## Public networks come from directory hosts

- POM Cloud lists the public networks from signed directory records kept by
  **directory hosts**. Machines no longer collect them from announces heard
  on the shared topic.
- Directory hosts find each other on the Mainline DHT and compare their
  lists every 10 minutes. A network's principal sends its record to them
  when it changes. Turning discovery off now withdraws the network from the
  listing at once with a signed withdrawal, instead of letting it expire
  over a week.
- **Network settings > Relay** has a new card, "Help other machines find
  public networks". Automatic hosts the directory while this machine is the
  principal of a public network the internet reaches. On hosts always. Off
  keeps only this machine's own network listed. The command line can fix
  the choice with `--directory-host auto|on|off` (`POM_DIRECTORY_HOST`).
- The relay boards are refreshed every 4 minutes, plus whenever the listing
  changes, instead of every 90 s.

## Known limits

- Directory hosts on the DHT are reachable over IPv4 only. An IPv6-only
  machine finds public networks through the built-in seed hosts.
- A secondary admin does not subscribe to the principal's membership feed
  yet. It keeps learning members from their announces.
