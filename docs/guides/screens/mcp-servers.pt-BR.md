---
id: screen-mcp-servers
label: Servidores MCP
summary: Servidores MCP remotos cujas ferramentas o Chat e os agentes usam
title: Servidores MCP
route: /config/mcp-servers
order: 284
---

:::lead
Servidores MCP é onde você cadastra servidores MCP remotos pelo endereço. As ferramentas deles passam a valer no Chat, nos agentes de código e em todo agente de plugin desta máquina, sem configurar nada em cada um: o POM chama o servidor por eles. Cada servidor aparece como mais um grupo de ferramentas, com o nome `mcp-` e o id do servidor, ao lado dos plugins.
:::

:::steps
### Adicionar um servidor
Dê um nome e o endereço MCP do servidor (por exemplo `https://example.com/mcp`). Se o servidor pede uma chave, coloque num cabeçalho, normalmente **Authorization** com `Bearer` e a chave. Clique em **Adicionar servidor**: o POM conecta antes, e um servidor que não responde não é salvo.
### Ver o que ele oferece
Cada servidor mostra quantas ferramentas tem, ou por que a última tentativa falhou; **Ver as ferramentas** lista cada uma com o que ela faz. **Testar** conecta de novo agora.
### Ver o MCP deste nó
O primeiro painel é o MCP do próprio POM: o endereço e todas as ferramentas que ele oferece, as embutidas, as de cada plugin e as de cada servidor. **Conectar um agente pi** explica como apontar um agente pi para ele.
### Alterar ou remover
**Alterar** muda o nome, o endereço ou se está ativo; os cabeçalhos salvos continuam, a menos que você os substitua. **Remover** esquece o servidor.
:::

:::note
Você também pode pedir ao Chat para cadastrar um servidor MCP, passando o endereço. Só você, no painel desta máquina, pode adicionar ou remover servidores: agentes e plugins usam as ferramentas, mas não cadastram servidores. Os valores dos cabeçalhos ficam guardados criptografados com a identidade desta máquina e nunca são mostrados de novo.
:::

:::deep docs/subsystems/mcp-servers.md
Como funcionam os servidores MCP remotos, as ferramentas de web e o visualizador de arquivos
:::
