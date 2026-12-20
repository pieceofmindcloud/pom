---
id: screen-preferences-admin
label: Preferências administrativas
summary: Chaves da rede inteira, reservadas à autoridade da rede
title: Preferências administrativas
route: /config/preferences/admin
order: 270
---

:::lead
Preferências administrativas são as chaves que mudam a rede inteira, não só esta máquina, e que só a autoridade da rede pode virar.
:::

![Preferências administrativas: transporte QUIC, logs de processo entre nós e chat da rede.](../images/pt-BR/preferences-admin.webp)

:::cards
### Transporte QUIC
Ligado, os novos saltos de inferência preferem HTTP/3 sobre QUIC. O QUIC sempre leva TLS 1.3 e volta para HTTP ou HTTPS quando um peer não consegue usá-lo.
### Logs de processo entre nós
Ligado, cada nó manda uma cópia do log de processo a cada administrador por um canal separado; o Console do cluster da tela Logs lê isso, sem plugin; o plugin de Logs também guarda um histórico. A fila descarta linhas sob pressão, então a inferência nunca é segurada.
### Chat da rede
O canal de conversa de baixa prioridade entre os participantes. Mensagens e arquivos viajam pela rede e são validados pela máquina principal.

Como a rede é vista, quem entra nela e como as máquinas se conectam são as três perguntas da tela Informações da rede, não chaves daqui.
:::

:::deep docs/subsystems/p2p-network.md
Transporte, logs e chat entre máquinas
:::
