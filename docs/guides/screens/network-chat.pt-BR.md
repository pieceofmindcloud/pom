---
id: screen-network-chat
label: Chat da rede
summary: Converse com as pessoas das máquinas da sua rede
title: O Chat da rede
route: /network-chat
order: 40
---

:::lead
O Chat da rede é uma conversa entre as máquinas da rede, não com um modelo: as pessoas que operam cada máquina escrevem aqui, e arquivos podem ir junto. À direita, quem está online.
:::

![O Chat da rede, com as mensagens no meio e as máquinas online à direita.](../images/pt-BR/network-chat.webp)

:::cards
### Rede
A sala que todo membro da rede lê. Mensagens e arquivos viajam pela própria rede, e a máquina principal os valida.
### Lobby
A sala do administrador com as máquinas que estão pedindo para entrar. Cada candidata tem uma conversa própria, com **Aprovar** e **Recusar** acima das mensagens. Só aparece quando a rede mantém o lobby aberto. Uma máquina que pede como validador aparece assim: ela confere o trabalho das outras máquinas e não serve modelo.
:::

:::note Baixa prioridade de propósito
O tráfego do chat cede lugar à inferência: uma mensagem nunca atrasa uma pergunta sendo respondida.
:::

:::note Mensagens não lidas
O Network Chat é uma aba da tela Networks. A entrada Networks do menu, o ícone dela no dock e a aba contam as mensagens que você não leu (incluindo o lobby, para um admin); abrir a aba marca como lidas.

Numa máquina que entrou em outras redes, uma fileira de botões abaixo do cabeçalho escolhe de qual rede é o Chat, a sua primeiro, cada uma com o papel que você tem nela, como no Dashboard e na tela de Deploy. O Chat de outra rede tem só a sala principal.
:::

:::deep docs/subsystems/p2p-network.md
Como o chat viaja entre as máquinas
:::
