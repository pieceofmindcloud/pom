---
id: screen-my-machine
label: Minha máquina
summary: A identidade, o nome, o endereço anunciado e como esta máquina se conecta
title: Minha máquina
route: /config/my-machine
order: 200
---

:::lead
Minha máquina mostra quem esta máquina é na rede - a chave, as portas, o perfil e a autoridade - e deixa mudar as três coisas que são suas: o nome, o endereço que ela anuncia e como ela se conecta.
:::

![Minha máquina: o painel de identidade no topo, depois o cartão de backup e o nome da máquina.](../images/pt-BR/my-machine.webp)

:::cards
### node_id
A identidade da máquina na rede, derivada do arquivo de chave dela. Nunca é o IP: apagar essa chave cria uma máquina nova aos olhos das outras.
### Portas
P2P (descoberta), gateway (esta interface e a API) e inferência (os saltos entre máquinas).
### Perfil e autoridade
Administrador, worker, validador ou visitante, e se esta máquina é a administradora principal, uma secundária ou nenhuma das duas. Um validador é um worker que reexecuta trabalho amostrado para conferir os outros e não serve modelo.
### Nome da máquina
Só um rótulo para as outras. Vazio, usa o hostname do sistema.
### Endereço anunciado
Um endereço ou nome DNS opcional que as outras tentam primeiro. Vazio, o nó descobre os próprios endereços: o público que os relés observaram, senão o da rede local. É uma dica, nunca a identidade. **Anunciar somente este endereço** faz dele o único endereço direto que as outras recebem: quando o endereço é de uma das interfaces desta máquina, o nó também escuta só nele e no endereço da rede local (a partir da próxima iniciação), para que dois nós num mesmo computador - um na rede do host, outro num contêiner - parem de alternar entre vários caminhos iguais, o que ocupava o processador, e as máquinas da mesma rede local ainda a encontrem. Os relés continuam como reserva.
### Conexões
Como esta máquina alcança a rede. Com o iroh ligado, ela usa descoberta, relés e furos de NAT. Com o iroh desligado, não usa nada disso: fala e é alcançada só nos endereços que anuncia - o worker que o mundo externo nunca vê, para uma máquina que o hub ou a rede local discam direto. Desligar o iroh vale na hora; religá-lo vale na próxima iniciação, e um modo ligado pela linha de comando fica até a flag ser retirada. Uma máquina atrás de NAT não pode ter o iroh desligado: sem furar o NAT seus endereços param de responder e o hub a recusa.
### Na rede local
Para cada rede: se esta máquina se anuncia aos membros da rede na rede local (um administrador), se também aparece listada para toda máquina da rede local - uma rede pública, ou uma privada com a janela de pareamento aberta, e até quando - ou se só escuta (qualquer outra máquina, ou uma pedindo para entrar). O administrador principal decide como uma rede é listada em Informações da rede. Quando a máquina não tem endereço nenhum na rede local - anuncia só um endereço que não está nela e não acha um endereço local próprio ao lado, como dentro de um contêiner - uma linha âmbar avisa: o que ela anuncia ali não leva endereço, então nenhuma máquina consegue listá-la nem alcançá-la.
### Backup desta máquina
O arquivo que este cartão salva restaura a chave desta máquina, a rede dela (admins, cartão, lista de admissão e banimentos), a chave de conexão e o nome - sem modelos, chaves de API, chaves de provedores, conversas ou outras redes. Ele é selado com uma frase secreta de pelo menos 12 caracteres, que não é salva em lugar nenhum, e fazê-lo pede a senha do painel de novo. O arquivo e a frase secreta são a rede: guarde os dois separados e em segurança. O cartão mostra quando foi o último backup, com um ponto âmbar quando os admins, o cartão ou a lista de admissão mudaram desde então. Para restaurar, veja Primeiros passos; nunca restaure com esta máquina ainda ligada, porque duas máquinas com a mesma chave quebram as conexões uma da outra.
### Descoberta
Como esta máquina é encontrada e encontra as outras, parte por parte, cada uma com quando funcionou pela última vez ou desde quando falha, e o host ou relay envolvido. **pkarr**: o registro que esta máquina publica para que a encontrem pela chave, se ele foi pela DHT ou por um relay pkarr, se a DHT responde, as últimas buscas e os relays pkarr de reserva, com a origem de cada um. **Relays**: os relays com que mantém conexão (em âmbar quando deveria ter um e não tem), seu NAT, como alcança cada par e quais passam por um relay. **Hosts do diretório**: os hosts do diretório de redes públicas com que sincroniza, e o que serve quando ela mesma hospeda um. Um admin escolhe outra máquina da rede no topo. Cada tentativa está na aba Descoberta de Logs, e uma falha que dura vai para a linha do tempo da rede e para o sino.
### Delegação aos admins
Num worker da própria rede: se os admins dessa rede podem baixar modelos e gerenciar plugins nesta máquina a partir do próprio painel. Foi escolhida ao entrar; **Delegar aos admins** e **Retirar delegação** mudam isso na hora. Sem delegação, esta máquina recusa esses pedidos de qualquer outro nó, inclusive de um admin.
:::

## Redes em que entrou

Quando esta máquina está em redes além da sua, **Redes em que entrou** as lista, a mesma lista de Configurações > Esta máquina > Redes em que entrou: cada uma com o papel desta máquina lá, a ligação e o crédito restante e gasto, com um total abaixo. Uma máquina trabalha para uma rede por vez: a sua, ou uma rede em que entrou como worker, marcada **servindo**. Um clique numa rede abre a página dela, onde se definem o limite de disco e a delegação. Uma rede cujas respostas esta máquina confere mostra o estado da conferência ao lado do nome, e **Trabalho de conferência**, abaixo da lista, diz quantas respostas esta máquina executou de novo no último dia, por quanto tempo, e quantas aguardam ela ficar ociosa.

:::note Trabalhando para outra rede
Enquanto esta máquina trabalha para outra rede, a sua rede continua ligada mas não serve modelo, e a tela de Implantar avisa isso. Saia daquela rede para servir a sua de novo.
:::

:::warn Sair da rede
**Sair da rede** desconecta esta máquina da rede em que ela entrou. A rede local própria dela volta exatamente como estava.
:::

:::deep docs/subsystems/p2p-network.md
Identidade, endereços e como os peers são alcançados
:::
