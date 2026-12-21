---
id: screen-administration
label: Administradores
summary: O principal, os admins secundários e a cadeia de promoções
title: Administradores
route: /config/administration
order: 240
---

:::lead
Administradores mostra quem governa a rede: o administrador principal, cuja chave da máquina é a chave da rede, os secundários e o registro de quem promoveu quem.
:::

![Administradores: o principal e um administrador secundário, e a cadeia de promoções.](../images/pt-BR/administration.webp)

:::cards
### Principal
A autoridade final: configurações, chaves e a lista de admins vêm dele. A rede é a chave da máquina dele, então o principal nunca troca de mãos; um backup dessa máquina é o que guarda a rede se ela se perder.
### Administradores secundários
Implantam modelos, decidem admissões e removem workers e visitantes - e nada mais. Só o principal os promove ou rebaixa.
### Cadeia de promoções
Cada admin secundário com o principal que o promoveu. O principal assina essa lista, e toda máquina a segue.
:::

:::diagram profiles
O admin principal governa a rede; o admin secundário implanta e admite; o worker serve camadas; o visitante conversa com os modelos.
:::

:::deep docs/subsystems/security-model.md
Papéis, a lista de admins e o que cada um pode fazer
:::
