---
id: screen-networks
label: POM Cloud
summary: Ache outras redes, compartilhe a sua, entre em várias e saia delas
title: POM Cloud
route: /public-networks
order: 20
---

:::lead
POM Cloud (Redes, nas versões anteriores) é o diretório: a sua própria rede fica no topo e, abaixo dela, as redes públicas que esta máquina encontrou, com onde ficam, quantas máquinas têm, que modelos servem e a que distância estão de você.
:::

![POM Cloud numa máquina que está em três redes privadas: os totais, o mapa (uma rede privada não publica lugar, então não desenha ponto), as suas redes com aquela para a qual esta máquina trabalha marcada servindo, e a lista com a latência medida.](../images/pt-BR/networks.webp)

Quando nenhum diretório respondeu a esta máquina (nenhum host e nenhum relé de diretório pôde ser alcançado), um aviso amarelo acima da lista diz isso: a lista então mostra só as redes que esta máquina já conhecia, o que numa máquina nova é nada. Verifique o acesso da máquina à internet e se um firewall bloqueia UDP ou HTTPS, depois aperte Atualizar.

## O mapa

Acima da lista, o POM Cloud mostra totais - redes, máquinas, VRAM e modelos como as redes os publicam, quantas aceitam novos membros (pressione para ver só essas) e a mais próxima - e um mapa do mundo com cada rede que publicou onde fica. O tamanho do ponto é o número de máquinas e a cor, a latência que esta máquina mediu (pressione **Medir latência**; cinza até lá); um anel verde-água indica que aceita novos membros, um ponto vazado tracejado que roda outra versão, um halo suave que publicou só a cidade. A sua máquina é o pino **Você**, com uma linha até cada rede em que você está. Passe o mouse num ponto para ver os números e clique para abrir o painel. Role ou use **+** e **-** para aproximar, arraste para mover; redes próximas aparecem como um ponto numerado até você aproximar. Numa tela larga a lista fica ao lado do mapa: **Suas redes** primeiro (a sua, a para qual esta máquina trabalha marcada servindo, as que você visita ou valida, cada uma com seu Chat), depois as outras em linhas compactas que dá para ordenar; apontar para uma linha acende o ponto dela, e vice-versa. **Ocultar mapa** mantém o mapa fechado neste navegador e traz de volta a tabela completa.

## Modelos

A aba **Modelos** responde "onde posso rodar este modelo?": cada modelo que as redes publicam, e cada um que uma rede em que você entrou serve a você mesmo sem publicar nada, com quantas redes e máquinas o servem e a melhor latência medida até uma delas. Os modelos que você já pode usar - na sua rede ou numa em que entrou - vêm primeiro. **Usar no Chat** abre o Chat com esse modelo escolhido; para um modelo que só outras redes servem, abre o lobby da melhor delas para você pedir para entrar. Selecionar um modelo lista todas as redes que o servem.

![A aba Modelos: cada modelo com suas redes, máquinas e melhor latência, e as redes que servem o selecionado - aqui um modelo de uma rede privada que esta máquina visita.](../images/pt-BR/cloud-models.webp)

## Várias redes ao mesmo tempo

A sua própria rede está sempre ligada. Entrar em outra rede a acrescenta ao lado da sua, e nada reinicia. Uma máquina trabalha para uma rede por vez: entrar numa como worker faz a sua rede parar de servir (você é perguntado antes, e é recusado enquanto a sua rede tem outros membros, pois ela continua servindo a eles). Como visitante ou validadora, ela pode entrar em quantas redes quiser. O ícone de redes na barra superior lista essas redes e sai de qualquer uma; Minha Máquina define o que cada uma pode usar aqui.

## Lendo uma linha

:::cards
### Nome e lugar
O nome público e a cidade que a rede publicou, com a distância até a sua rede embaixo.
### Alcance e latência
Se a rede publicou uma rota direta ou só um relé. Depois de **Medir latência**, o tempo que ela leva para responder, em verde abaixo de 60 ms, âmbar abaixo de 150 ms, laranja abaixo de 300 ms e vermelho acima disso. Nenhum IP aparece.
### Nós e VRAM
Quantas máquinas a rede tem e quanta memória de vídeo elas somam. Um traço quer dizer que a rede não publica esse número.
### Modelos servidos
Os modelos em serviço lá, no máximo três na linha e a lista completa no painel lateral.
:::

Clicar numa linha abre um painel à direita com a descrição, as regras e os papéis que a rede aceita, e as ações: **Pedir para entrar**, **Lobby** para conversar com os administradores antes de pedir, **Sair da rede** para uma rede em que você está, **Mais detalhes** com todos os campos técnicos, e **Linha do tempo**: o que esta máquina viu acontecer naquela rede, do mais recente ao mais antigo - a aprovação, mudanças na situação desta máquina, administradores entrando e saindo de vista, mudanças no cartão da rede, uma expiração ou um banimento, renovações da chave e os erros pelo caminho. Uma linha que se repete aparece uma vez, com quantas vezes e quando foi a última; **Só avisos e erros** esconde o resto. Quando os administradores de uma rede mudam algo em como esta máquina participa - as configurações, se ela vê todas as implantações ou só as suas, se um worker pode usar os modelos - o sino também avisa, com um botão para a linha do tempo. Quando a máquina está em mais de uma rede, o ícone de redes na barra superior também abre a linha do tempo de cada uma. Quando um lobby não alcança sua rede - máquinas numa rede local sem internet - ele oferece um campo para o endereço do principal nesta rede local (`192.168.0.10`, ou com porta). **Nesta rede local**, acima da lista, mostra as redes cujos administradores se anunciam nesta rede local - redes públicas, e uma privada enquanto o principal mantém uma janela de pareamento aberta -, deixando de fora as redes em que esta máquina já está. **Conversar** abre o lobby dessa rede, que alcança o administrador direto pela rede local, sem internet. A seção só é procurada enquanto esta tela está aberta. Ao pedir para entrar como worker, dá para marcar **Entrar como validador**: a máquina passa a reexecutar trabalho amostrado para conferir as máquinas da rede, recebe uma pequena parte, precisa do modelo no disco (GPU é opcional) e nunca serve inferência. Ela lê os prompts e respostas dos pedidos que confere.

Um escudo ao lado dos papéis de uma rede quer dizer que ela carimba as respostas que dá a visitantes, então elas podem ser conferidas. Pedir para entrar numa delas como visitante mostra **Conferir as respostas desta rede com meus próprios modelos**, marcado por padrão: de vez em quando esta máquina pede a prova de uma resposta e a executa de novo num modelo que ela tem. A escolha fica nesta máquina; nunca é enviada à rede, e pode ser mudada depois na página da rede.

## Barra de ferramentas

:::steps
### Buscar
Digite um nome, uma organização ou uma cidade e clique em **Buscar**.
### Filtrar
**Filtros** abre país, cidade, raio de distância e ordem. Qualquer mudança volta para a primeira página.
### Medir latência
Mede quanto cada rede da página leva para responder e reordena por isso.
### Adicionar uma rede ou compartilhar a sua
**Adicionar rede** lê o arquivo de cartão que uma máquina de outra rede te passou. **Compartilhar** (na sua própria linha) baixa o cartão da sua rede - a chave, o nome e as configurações públicas dela, assinados - para levar a outra máquina. Um cartão não guarda segredo.
:::

:::note Perto é melhor
Uma pergunta atravessa uma máquina de cada vez, então a distância entre elas pesa em cada token. Prefira redes na sua cidade ou região.
:::

:::warn Uma rede pública vê as suas perguntas
Numa rede pública a sua máquina também trabalha para os outros, e as deles para você. Deixe os dados sensíveis numa rede privada.
:::

:::deep docs/subsystems/p2p-network.md
Descoberta, o diretório público e como uma rede é alcançada
:::
