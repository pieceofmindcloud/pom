---
id: screen-administration
label: Administrators
summary: The principal, the secondary admins and the promotion chain
title: Administrators
route: /config/administration
order: 240
---

:::lead
Administrators shows who governs the network: the principal administrator, whose machine's key is the network's key, the secondary ones, and the record of who promoted whom.
:::

![Administrators: the principal and a secondary administrator, and the promotion chain.](../images/en/administration.webp)

:::cards
### Principal
The final authority: settings, keys and the list of admins come from it. The network is its machine's key, so the principal never changes hands; a backup of that machine is what keeps the network if the machine is lost.
### Secondary administrators
They deploy models, decide admissions and remove workers and visitors - and nothing else. Only the principal promotes or demotes them.
### Promotion chain
Every secondary admin with the principal that promoted it. The principal signs that list, and every machine follows it.
:::

:::diagram profiles
The principal admin governs the network; the secondary admin deploys and admits; the worker serves layers; the visitor talks to the models.
:::

:::deep docs/subsystems/security-model.md
Roles, the admin roster and what each one may do
:::
