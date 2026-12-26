---
id: screen-networks-menu
label: Ícone de redes
summary: As redes em que esta máquina está, pela barra superior
title: O ícone de redes
route: /
order: 22
---

:::lead
O ícone de redes na barra superior aparece quando esta máquina está numa rede além da sua. Um clique lista a sua rede e cada rede em que ela entrou, como cada uma está, e sai de qualquer uma delas.
:::

![O ícone de redes aberto: a própria rede no topo, depois a rede para a qual esta máquina trabalha (servindo), uma em que valida e uma que ela visita.](../images/pt-BR/networks-menu.webp)

:::cards
### Estado
**conectada** quando as máquinas da rede estão à vista, **conectando** enquanto esta máquina chega até elas, **inacessível** quando aquela rede não está rodando aqui. Enquanto alguma rede não está conectada, o ícone aparece riscado com um ponto âmbar.
### Papel
O que esta máquina é naquela rede: worker (serve camadas lá), admin secundário (aquela rede a promoveu: implanta modelos lá e decide admissões), validadora (refaz trabalho amostrado lá) ou visitante (pergunta aos modelos daquela rede). A única rede que a máquina serve, a sua ou a para qual trabalha, aparece marcada **servindo**.
### Máquinas
Quantas máquinas daquela rede esta máquina vê, onde ela trabalha ou valida. Uma rede que você só visita não mostra contagem: como visitante você vê os modelos dela, não o seu interior.
### Abrir
Um clique no nome de uma rede abre as configurações dela: Informações da rede para a sua rede, a página própria de uma rede em que você entrou.
### Sair
Sai daquela rede depois de perguntar. A sua rede e as outras redes continuam, e nada reinicia. Entrar de novo exige uma nova aprovação.
:::

:::note A sua rede
A sua própria rede não pode ser deixada: ela está sempre ligada.
:::

:::deep docs/subsystems/http-api.md
As rotas de participação em redes
:::
