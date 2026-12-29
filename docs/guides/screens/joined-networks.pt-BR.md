---
id: screen-joined-networks
label: Redes em que entrou
summary: As redes em que esta máquina entrou, as regras delas e o que cada uma pode usar aqui
title: Redes em que entrou
route: /config/networks
order: 205
---

:::lead
Redes em que entrou lista as redes em que esta máquina entrou além da sua, em Configurações > Esta máquina. Cada uma tem a sua página: o que o principal dela publicou, o que as regras dela dão a esta máquina e o que ela pode usar aqui.
:::

## Que configuração é de que rede

Uma máquina em várias redes tem três tipos de configuração, e cada tela de configurações diz abaixo do título de qual tipo ela é.

:::cards
### Minha Rede
As páginas da sua rede: informações, participantes, administradores e a chave de conexão. Elas dizem "Rede: <nome>, a rede própria desta máquina".
### Esta máquina
O que vale para esta máquina em todas as redes em que ela está: Minha máquina, Redes em que entrou e API keys, e em Configurações as preferências, o armazenamento, os provedores e os servidores MCP. Com mais de uma rede elas dizem "Vale para esta máquina em todas as redes em que ela está". Uma API key funciona só nesta máquina e alcança os modelos da sua rede e de todas as redes em que ela entrou.
### Uma rede em que entrou
As configurações dela são do principal dela, lidas aqui como foram enviadas por último a esta máquina. Só o que ela pode usar aqui é seu para mudar.
:::

## A página de uma rede

:::cards
### Esta máquina lá
O papel dela (worker, admin secundário, validadora ou visitante, e **servindo** para a rede para a qual trabalha), a ligação, as máquinas à vista, o modelo que serve lá e quando entrou.
### O que as regras dela dão a esta máquina
Decidido pelos admins dessa rede para o papel desta máquina: se ela pode usar os modelos da rede (um worker só pode quando os admins deixam os workers consumirem), se vê todas as implantações ou só aquelas de que serve uma parte, se um visitante pode usar o Chat da rede, e se o trabalho de GPU é medido e os visitantes pagam.
### Sobre a rede
A descrição, as regras e os canais, a listagem, a entrada e as conexões, e o local, como o principal dela publicou.
### Conferência
Numa rede em que esta máquina é visitante: se essa rede carimba as respostas, e se esta máquina as confere (**Conferir as respostas desta rede**, aplicado na hora). O estado diz o que as conferências encontraram na última semana: **Verificada**, **Suspeita** (uma resposta amostrada errou), **Falhando** (uma prova não entregue em uma hora, uma adulterada, uma resposta gulosa que errou ou três erros amostrados), **Não dá para conferir aqui** (falta o modelo nesta máquina ou o backend dela não está calibrado), **Ainda não conferida** ou **Não conferida aqui**. Abaixo, as contagens, as respostas pedidas por dia (espalhadas ao acaso; zero não pede nada; desligada, a máquina ainda pede algumas sem conferir, para a rede nunca saber quem confere) e cada conferência, que abre nos tokens que erraram. Uma falha também toca o sino e é relatada ao principal da rede, que pode executá-la de novo antes de bloquear uma máquina; cada conferência diz se o relato foi aceito, aguarda o principal ou foi recusado. Nada é reembolsado: uma rede em que você não confia, você deixa. As conferências rodam uma por vez enquanto esta máquina está ociosa.
### O que ela pode usar aqui
Para a rede para a qual esta máquina trabalha e para qualquer rede em que ela valida: o máximo de disco que os modelos que ela traz podem ocupar aqui (vazio é sem limite). Só a rede para a qual ela trabalha pode também gerenciar esta máquina. Uma mudança mostra a barra de salvar embaixo; **Salvar** aplica na hora. Ir para outra tela antes de salvar pergunta antes: **Ficar** mantém você na tela para salvar, **Sair sem salvar** descarta as alterações. Abaixo, o crédito restante lá e o que foi gasto; o que esta máquina ganhou como worker ainda não é registrado nela.
:::

**Linha do tempo** mostra o que aconteceu nessa rede, e **Abrir o Dashboard dela** mostra as implantações dela como os admins respondem. Onde aquela rede fez esta máquina admin secundário, a página diz isso, o Dashboard dela é o de admin, e **Implantar nela** abre a tela Implantar nessa rede.

:::note Fora de vista
Quando o principal da rede está fora de vista, a página mostra as últimas configurações que ele enviou. Sair de uma rede se faz pelo ícone de redes na barra superior ou pela tela Redes.
:::

:::deep docs/subsystems/http-api.md
As rotas de participação
:::
