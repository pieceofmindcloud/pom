---
id: screen-storage
label: Armazenamento
summary: Onde ficam os modelos, as fatias e os projetos dos plugins nesta máquina
title: Armazenamento
route: /config/storage
order: 310
---

:::lead
Armazenamento diz a esta máquina onde procurar modelos, além da pasta compartilhada que os plugins usam para projetos.
:::

![Armazenamento: o workspace de projetos, as pastas de modelos inteiros e, à direita, o que a detecção automática encontraria.](../images/pt-BR/storage.webp)

:::cards
### Workspace de projetos
Uma raiz compartilhada para os projetos do usuário e os dados de cada plugin, separada das pastas de modelos. Vazio volta ao padrão.
### Modelos inteiros
Pastas só de leitura, cada uma lida pelo que é: um repositório do Ollama, uma biblioteca do LM Studio ou uma pasta comum de GGUF. **Mais uma pasta** para outras. Um arquivo copiado à mão para uma delas aparece depois de **Varrer pastas**, sem esperar a próxima varredura.
Um arquivo que outra máquina envia vai para uma das pastas de modelos inteiros: a primeira, ou a que você escolhe ao aceitar a oferta. Não existe mais pasta de fatias: a implantação serve cada faixa direto do modelo inteiro (fatias virtuais).
:::

:::note Salvar
Assim que algo muda, o **Salvar** aparece no rodapé da tela, com **Descartar alterações** ao lado. Ir para outra tela antes de salvar pergunta antes: **Ficar** mantém você na tela para salvar, **Sair sem salvar** descarta as alterações.
:::

:::note Uma pasta que ainda não existe
Salvar uma pasta que não existe cria a pasta, desde que o caminho seja absoluto. Um caminho que aponta para um arquivo é recusado.
:::

:::deep docs/subsystems/slicing.md
Leitura do catálogo e onde as fatias são escritas
:::
