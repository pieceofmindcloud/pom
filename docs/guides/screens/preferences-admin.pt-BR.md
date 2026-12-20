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

![Preferências administrativas: transporte QUIC, logs de processo entre nós, chat da rede e descoberta local.](../images/pt-BR/preferences-admin.webp)

:::cards
### Transporte QUIC
Ligado, os novos saltos de inferência preferem HTTP/3 sobre QUIC. O QUIC sempre leva TLS 1.3 e volta para HTTP ou HTTPS quando um peer não consegue usá-lo.
### Logs de processo entre nós
Ligado, cada nó manda uma cópia do log de processo a cada administrador por um canal separado; o Console do cluster da tela Logs lê isso, sem plugin; o plugin de Logs também guarda um histórico. A fila descarta linhas sob pressão, então a inferência nunca é segurada.
### Chat da rede
O canal de conversa de baixa prioridade entre os participantes. Mensagens e arquivos viajam pela rede e são validados pela máquina principal.
### Relays
Quais relays as máquinas podem usar para se alcançar: todos, só os da própria rede (o padrão de uma rede nova) (os relays dedicados e as máquinas da rede que fazem relay, sem nenhum relay público de terceiros) ou nenhum. O tráfego por um relay já é criptografado de ponta a ponta, então o relay não consegue lê-lo, mas vê quais máquinas conversam, quando e quanto. Sem relay, só funcionam conexões diretas: uma máquina atrás de NAT sem porta aberta não alcança as outras. Abaixo da escolha, "Workers também fazem relay para os membros" deixa os workers alcançáveis pela internet fazerem relay para as máquinas da rede; desligado, que é o padrão, só os administradores fazem, e um worker nunca vê quem conversa com quem. Só o principal altera os dois, e todas as máquinas aplicam em segundos.
### Encontrar-se na rede local
Se as máquinas da rede se procuram por mDNS na rede local. Só é preciso quando elas dividem uma rede local sem internet; com internet elas já se encontram. **Desligado** é o padrão. **Janela de pareamento** liga por 5 a 60 minutos, para trazer máquinas, e desliga sozinha; **Fechar agora** encerra antes. **Sempre ligado** é para uma rede local que nunca tem internet. Só os administradores da rede se anunciam, sob um nome próprio desta rede, e as outras máquinas só escutam; quem estiver nessa rede local vê as chaves dos administradores enquanto está ligado. Só o administrador principal muda isso, e todas as máquinas aplicam em segundos.
### Descoberta local automática
Deixa as máquinas da mesma rede local se acharem por broadcast. Vem desligada.
:::

:::deep docs/subsystems/p2p-network.md
Transporte, logs e chat entre máquinas
:::
