---
id: screen-models
label: Modelos
summary: Os arquivos GGUF inteiros encontrados nesta máquina
title: Modelos
route: /models
order: 60
---

:::lead
Modelos lista cada modelo GGUF inteiro encontrado nas pastas desta máquina: um repositório do Ollama, uma biblioteca do LM Studio ou uma pasta comum de GGUF. Modelos multipart continuam em uma única entrada, com cada parte física (por exemplo, `0001-of-0004`) e seu tamanho listados abaixo; cada parte pode ser apagada individualmente. As abas **Imagem**, **Visão (mmproj)** e **Rascunhos MTP** listam os arquivos locais e permitem apagá-los individualmente. Toda exclusão pede confirmação em um diálogo; apagar um arquivo usado pelo modelo em execução ou como projetor/rascunho ativo mostra um aviso adicional de interrupção. Para baixar um modelo, use Procurar Modelos, a tela do plugin do Hugging Face.
:::

![Modelos: uma linha por modelo, com origem, camadas, arquitetura, projetor de visão, tamanho e ações.](../images/pt-BR/models.webp)

:::video https://www.youtube.com/watch?v=lCYW3TJ70M8
Vídeo: as telas de Modelos - modelos inteiros, fatias e transferências - explicadas.
:::

:::cards
### Camadas e arquitetura
Lidas do cabeçalho do GGUF, sem carregar o modelo. O número de camadas é o que uma implantação divide em faixas.
### Arquivos de visão e MTP
As abas **Visão (mmproj)** e **Rascunhos MTP** mostram arquivos locais, caminhos, metadados e tamanhos. O projetor de visão associado a um modelo também aparece em sua linha. **Visão e MTP** liga a este modelo um projetor ou rascunho MTP encontrado em qualquer máquina da rede.
### Modelos de imagem
A aba **Imagem** lista os arquivos de imagem das mesmas pastas com o que cada um é: modelo de difusão, text encoder, VAE, checkpoint, LoRA, ControlNet, CLIP Vision ou upscaler, lido do cabeçalho do próprio arquivo, nunca do nome. Família e tipo de dado vêm do mesmo cabeçalho. Esses arquivos são apagados daqui; não são fatiados.
### Modelos de áudio
A aba **Áudio** lista os modelos de fala para texto (os arquivos `ggml-*.bin` do Whisper), reconhecidos pelo cabeçalho: o tamanho do Whisper (tiny, base, small, medium, large) e se o modelo é multilíngue ou só inglês. Um administrador vê os arquivos de todas as máquinas da rede, cada um com as máquinas que o têm; os demais veem os desta máquina. Quem os serve é o plugin Whisper, pelo modo **Modelo de áudio** da tela Implantar.
:::

:::note De onde vêm estes arquivos
As pastas lidas são definidas em Configurações > Armazenamento. **Varrer de novo** lê de novo depois que você copia um arquivo à mão.
:::

:::note Nada é copiado para implantar
Uma implantação serve a faixa de cada máquina direto da própria cópia do GGUF inteiro: nenhuma fatia é escrita e nenhum peso viaja pela rede. Enquanto uma transferência de um admin mais antigo está em andamento, uma aba **Transferências** aparece aqui também.
:::

:::deep docs/subsystems/slicing.md
Como um GGUF é lido e cortado
:::
