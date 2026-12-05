---
id: screen-providers
label: Provedores
summary: Chaves de API de provedores de modelos e o modelo de fallback
title: Provedores de IA
route: /config/providers
order: 283
---

:::lead
Provedores é onde você cadastra suas próprias chaves de API de provedores comerciais de modelos: OpenAI, Anthropic, xAI, OpenRouter, Mistral, Cerebras, Groq, Greenference, ModelGo, Meta, DeepSeek e OpenCode. Os modelos deles passam a aparecer junto com os da rede POM, com o nome `modelo@provedor` (por exemplo `gpt-5@openai`), no Chat, na lista de modelos dos agentes de código e em todo app que lê o `/v1/models` deste nó. Só este nó usa essas chaves: as requisições saem desta máquina direto para o provedor, as outras máquinas da rede nunca chegam a elas, e nada dessas requisições é registrado.
:::

:::steps
### Cadastrar uma chave
Cole a chave no cartão do provedor e clique em **Salvar**. O POM testa a chave com o provedor antes; uma chave recusada não é salva e o cartão mostra o motivo. **Obter uma chave** abre a página do provedor onde as chaves são criadas.
### Ver o que está salvo
Uma chave salva mostra só os quatro últimos caracteres. **Trocar** cola uma nova; **Remover** apaga.
### Escolher um modelo de fallback
O **Modelo de fallback** é usado quando a rede POM não serve nenhum modelo: uma requisição para um modelo POM, ou sem modelo, vai para ele em vez de falhar. Enquanto o POM serve algum modelo, nada muda.
:::

:::note
As chaves ficam guardadas criptografadas com a chave de identidade desta máquina. Se a identidade da máquina for trocada, as chaves salvas não podem mais ser lidas e cada cartão pede para colar a chave de novo. Uma pessoa que entra neste nó com a própria conta (o business pack do plugin de logs) vê e edita só as próprias chaves aqui.
:::

:::deep docs/subsystems/providers.md
Como os provedores funcionam: donos, criptografia, roteamento e fallback
:::
