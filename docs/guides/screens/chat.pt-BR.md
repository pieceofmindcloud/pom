---
id: screen-chat
label: Chat
summary: Converse com o modelo que a rede serve
title: O Chat
route: /chat
order: 30
---

:::lead
O Chat conversa com o modelo que a sua rede serve, pela mesma rota compatível com a OpenAI que qualquer outro aplicativo usaria. Cada resposta pode mostrar quais máquinas trabalharam nela e quanto durou cada etapa.
:::

![O seletor de modelo com um modelo de outra rede escolhido, com o nome daquela rede.](../images/pt-BR/chat-network-models.webp)

![O Chat numa rede que ainda não serve nenhum modelo: a peça que falta e os três passos para chegar lá.](../images/pt-BR/chat.webp)

## Embaixo da caixa

:::cards
### Agentes
Quando um plugin desta máquina serve um agente (o plugin do Goose), um seletor ao lado do modelo permite conversar com ele. O agente trabalha na pasta de projetos da máquina, mostra cada ferramenta que executa e pede permissão antes de algo arriscado; feche-o em Configurações > Serviços.
### Modelo
Qual modelo responde. Só aparecem aqui os modelos que alguma máquina da rede está servindo. Quando esta máquina está em outras redes, os modelos delas vêm depois dos seus, com o nome **rede - modelo**; um cuja rede não responde agora aparece apagado. Perguntar a um deles passa por aquela rede, e é cobrado lá quando aquela rede cobra visitantes.
### Cabeça de inferência
Quando mais de uma máquina tem a primeira camada, este seletor escolhe por qual delas a pergunta entra. **Auto** balanceia pela fila de cada uma.
### Think
Aparece só para um modelo que sabe pensar antes de responder. A escolha fica com a conversa até você mudar.
### Widgets
Ligado por padrão. O modelo pode responder com widgets além de texto - cartões, tabelas, gráficos, métricas, passos, abas, formulários e botões de sugestão - desenhados dentro da própria resposta. O botão de um widget envia a mensagem dele como sua próxima pergunta; um formulário envia o que você preencheu. Desligar economiza os alguns milhares de tokens de instruções que cada mensagem leva; a escolha fica com a conversa.
### Páginas e arquivos
Um nome de arquivo na resposta abre o arquivo ao lado da conversa. Todo bloco de código HTML da resposta tem um botão **Visualizar** ao lado do copiar, que desenha a página ali sem salvar nada, e o link de uma página que nunca foi salva mostra esse código em vez de um erro. Para guardar a página, peça ao modelo que a salve: ele grava o arquivo no workspace desta máquina, depois que você confirma.
### Anexos
O clipe adiciona um ou mais arquivos à mensagem; imagens vão para modelos que têm visão. Um PDF vira texto antes do envio, e páginas escaneadas são lidas por OCR, que leva alguns segundos por página e pode trocar uma palavra, por isso esse anexo mostra uma marca OCR. Um PDF pode ter até 100 MB, 1000 páginas e 100 páginas escaneadas.
### Arquivos ao lado do chat
Quando uma resposta cita um arquivo do workspace desta máquina, como `snake.html` ou um relatório em PDF, o nome vira um link: clicar abre o arquivo num painel ao lado da conversa, uma página web rodando, um PDF ou uma imagem. A barra de cima atualiza o arquivo depois que o agente o muda, abre numa nova aba, amplia o painel ou fecha. Uma página web roda isolada do painel: ela não usa a sua sessão.
### Internet e servidores MCP
O modelo pode pesquisar na web e ler páginas por conta própria. Peça para ele cadastrar um servidor MCP, com o endereço, e as ferramentas dele passam a valer no Chat e em todos os agentes da máquina; veja Configurações > Servidores MCP.
:::

## Gerando imagens

Quando a rede serve um modelo de imagem, um menu **Gerar imagem** aparece embaixo da caixa. No **Automático** (o padrão) basta pedir uma imagem: o modelo escreve um prompt detalhado a partir da conversa e faz a imagem, e **Prompt** embaixo das imagens mostra o que ele escreveu. **Sempre imagem** manda toda mensagem direto para o fluxo, e **Só texto** nunca faz imagens. O mesmo menu escolhe o fluxo - cada modelo de imagem oferece um pronto de texto para imagem, e um administrador pode publicar qualquer fluxo do ComfyUI com **PoM > Publish to Chat**. Enquanto trabalha, a resposta mostra as peças se encaixando com o passo, e depois as imagens em miniatura. Um clique abre uma em tamanho cheio com **Baixar**. O mesmo menu escolhe o tamanho da imagem. Anexe uma imagem à mensagem para usá-la como base: a nova imagem parte dela (com o fluxo pronto, ou um publicado que aceite imagem). As imagens são copiadas para este nó e guardadas em `.comfyui/images` dentro do workspace, com o nome tirado do conteúdo, então continuam aqui quando a máquina que as fez sai da rede; a conversa guarda só esse nome. **Resposta em texto** volta para o modelo de linguagem.

Um administrador que publica um fluxo do ComfyUI escolhe quais entradas o Chat preenche (um texto, um número, uma chave, uma lista de opções, uma imagem) e escreve o que ele faz. Cada fluxo assim vira uma função: no **Automático** o modelo a chama quando a conversa pede, preenchendo os valores, e em **Funções**, no mesmo menu, **Executar...** abre um formulário com um campo por entrada, já com os valores do fluxo. Um fluxo pode fazer imagens, vídeo ou áudio; vídeo e áudio tocam na resposta, com **Baixar**. As mesmas funções funcionam pela API com qualquer chave deste nó, para programas que chamam ferramentas por conta própria.

## Ferramentas de plugins

Digite **@** na caixa para listar os plugins desta máquina que oferecem ferramentas (o harness, por exemplo) e escolha um: ele aparece como uma etiqueta acima da caixa, a conversa se lembra dele e o modelo pode usar as ferramentas desse plugin enquanto responde. O X da etiqueta o tira. Sem escolha, o modelo só vê as ferramentas que listam e abrem plugins, então ainda pode pedir um por conta própria. Uma ferramenta que pode alterar ou apagar algo pergunta antes num cartão acima da caixa, dentro da conversa: os argumentos ficam recolhidos numa linha e abrem numa caixa com rolagem, então um comando longo nunca esconde os botões. **Executar** roda, **Recusar** avisa o modelo que você disse não, e **Sempre permitir** liga o **Aprovar automaticamente** e roda. O botão **Aprovar automaticamente** na barra de título (guardado neste navegador) roda essas ferramentas sem perguntar, permite os pedidos de permissão de um agente de código e aprova na hora as aprovações de comando de um plugin (o Hermes Agent pedindo para rodar um comando aparece como aprovado automaticamente); uma pergunta de plugin com outras respostas continua esperando por você. Desligue para voltar a ser perguntado. Cada ferramenta que o modelo chamou aparece embaixo da resposta, recolhida, com o que enviou e o que voltou. Enquanto um plugin está na conversa, os eventos que ele publica (um agente que terminou, por exemplo) aparecem como cartões na conversa. O Chat fala com o próprio nó usando a sua sessão do painel; confirmações de plugins com botões continuam chegando no sino.

## Depois de uma resposta

Cada resposta traz uma linha curta com o tempo até o primeiro token e a velocidade da geração. Abrindo, aparece a telemetria completa: as máquinas do caminho, o tempo de rede entre elas, quanto durou cada salto e o formato do estado oculto que atravessou a rede. O pensamento, quando o modelo pensa, fica fechado acima da resposta e abre com um clique.

:::note Quando o Chat mostra uma peça faltando
Nenhuma máquina da rede está servindo um modelo ainda. O administrador vê os três passos que faltam - baixar um modelo, implantar, conversar - e onde cada um é feito. Uma máquina que acabou de entrar numa rede vê "Conectando" até a rede deixá-la entrar.
:::

:::note Enter envia
Enter envia a mensagem, Shift+Enter quebra a linha. As conversas ficam à esquerda, neste navegador.
:::

:::deep docs/subsystems/inference.md
O que acontece com uma pergunta entre o gateway e a última máquina
:::
