import { describe, expect, it } from "vitest";
import reference from "./locales.reference.json";
import { formatMessage, messageKeys, type MessageValues } from "./locales";

type ReferenceDump = {
  valuesByCase: Record<string, MessageValues>;
  records: Array<{
    locale: "en" | "pt-BR";
    key: string;
    case: string;
    result: string;
  }>;
};

const dump = reference as ReferenceDump;

// The dump is the frozen pre-ICU baseline. Keep intentional product-copy
// revisions here rather than rewriting the generated 1.8 MB single-line file.
const copyUpdates: Record<string, string> = {
  // A machine in several networks: each settings screen says which network it governs.
  "en:network.subtitle": "What this network publishes about itself, who may join it and how its machines connect.",
  "pt-BR:network.subtitle": "O que esta rede publica sobre si, quem pode entrar nela e como as máquinas dela se conectam.",
  "en:keys.connectionSubtitle": "The operator credential of this network: the same string on every machine of it.",
  "pt-BR:keys.connectionSubtitle": "A credencial de operador desta rede: a mesma string em todas as máquinas dela.",
  "en:keys.tokenSubtitle": "One token per harness. A token works on this machine only and reaches the models of your network and of every network it joined. Every request made with a token is attributed to it on the Logs screen.",
  "pt-BR:keys.tokenSubtitle": "Um token por harness. O token funciona só nesta máquina e alcança os modelos da sua rede e de todas as redes em que ela entrou. Toda requisição com token fica atribuída a ele na tela de Logs.",
  "en:myMachine.membershipsTitle": "Joined networks",
  "pt-BR:myMachine.membershipsTitle": "Redes em que entrou",
  "en:myMachine.membershipsSubtitle": "Each network this machine joined besides its own, with the credit it holds there. Open one to see its rules and what it may use here.",
  "pt-BR:myMachine.membershipsSubtitle": "Cada rede em que esta máquina entrou além da sua, com o crédito que ela tem lá. Abra uma para ver as regras dela e o que ela pode usar aqui.",
  // The network is its principal's key; what another machine imports is the network's card.
  "en:network.trustDocument": "Network card",
  "pt-BR:network.trustDocument": "Cartão da rede",
  "en:publicNetworks.addDetail": "Add a network from its card, a JSON file a machine of that network exports.",
  "pt-BR:publicNetworks.addDetail": "Adicione uma rede a partir do cartão dela, um arquivo JSON que uma máquina dessa rede exporta.",
  "en:publicNetworks.exportTrust": "Export the card of {name}",
  "pt-BR:publicNetworks.exportTrust": "Exportar o cartão de {name}",
  "en:publicNetworks.exportTrustDetail": "Share this network: downloads its card so another machine can add it",
  "pt-BR:publicNetworks.exportTrustDetail": "Compartilhar esta rede: baixa o cartão dela para que outra máquina a adicione",
  "en:publicNetworks.removeDescription": "{name} leaves this machine's list. Nothing changes on that network, and its card can be imported again.",
  "pt-BR:publicNetworks.removeDescription": "{name} sai da lista desta máquina. Nada muda naquela rede, e o cartão dela pode ser importado de novo.",
  "en:quickSetup.listing.privateDetail": "Listed nowhere. New machines come in with an invite or the network's card. For a team or company cluster, or a machine alone.",
  "pt-BR:quickSetup.listing.privateDetail": "Não aparece em lugar nenhum. Máquinas novas entram com um convite ou o cartão da rede. Para o cluster de uma equipe ou empresa, ou uma máquina sozinha.",
  "en:network.clusterVersionDiffers": "This machine holds a different roster or card than this node",
  "pt-BR:network.clusterVersionDiffers": "Esta máquina tem um rol de admins ou um cartão diferente dos deste nó",
  "en:network.clusterVersionSame": "Same roster and card as this node",
  "pt-BR:network.clusterVersionSame": "Mesmo rol de admins e cartão deste nó",
  // Deploy is a single menu entry; History opens from the deploy screen.
  "en:nav.deployments": "Deploy",
  "pt-BR:nav.deployments": "Implantar",
  // The model downloads moved to the Hugging Face plugin; Transfers keeps
  // only an older admin's file transfers and left the menu.
  // A received file lands in a whole-model folder the receiver picks.
  "en:transfers.receivedDetail":
    "Received files go into one of this machine's model folders; with more than one you pick it before accepting.",
  "pt-BR:transfers.receivedDetail":
    "Os arquivos recebidos vão para uma das pastas de modelos desta máquina; com mais de uma você escolhe antes de aceitar.",
  "en:transfers.title": "Transfers",
  "pt-BR:transfers.title": "Transferências",
  "en:transfers.subtitle":
    "Files an older admin sends to this machine. Model downloads moved to Search Models, the Hugging Face plugin's screen.",
  "pt-BR:transfers.subtitle":
    "Arquivos que um admin mais antigo envia para esta máquina. Os downloads de modelos foram para Procurar Modelos, a tela do plugin do Hugging Face.",
  // Models has no submenu now that the search is the Hugging Face plugin's.
  "en:guide.downloadGo":
    "Open Search Models to download a small model from Hugging Face. Not in the menu? Install the Hugging Face plugin in Plugins first.",
  "pt-BR:guide.downloadGo":
    "Abra Procurar Modelos para baixar um modelo pequeno do Hugging Face. Não está no menu? Instale antes o plugin do Hugging Face em Plugins.",
  "en:models.fullTitle": "Models",
  "pt-BR:models.fullTitle": "Modelos",
  "en:models.fullSubtitle": "Complete GGUF files found on this machine. Inspect multipart parts and manage local model files here.",
  "pt-BR:models.fullSubtitle": "GGUFs completos encontrados nesta máquina. Consulte as partes dos modelos multipart e gerencie os arquivos locais por aqui.",
  // "Network" beside "Networks" in the main menu read as the same thing twice.
  "en:nav.network": "My Network",
  "pt-BR:nav.network": "Minha Rede",
  // Every admin decides the cluster's process logs, not only the principal.
  "en:network.logsNotAuthority": "Only an admin decides this, and the decision applies to the whole cluster.",
  "pt-BR:network.logsNotAuthority": "Só um admin decide isso, e a decisão vale para o cluster inteiro.",
  // The cluster console lives in the core; the plugin keeps the history.
  "en:network.logsHowItWorks":
    "The admin only tells the network to collect: every node sends a copy to each admin over a separate p2p protocol. Each admin keeps the latest lines in memory for the cluster console on the Dashboard, with no plugin; the Logs plugin, when active, also keeps the history by deployment for the Deployment Logs screen.",
  "pt-BR:network.logsHowItWorks":
    "O admin só avisa a rede para coletar: cada nó envia uma cópia para cada admin por um protocolo p2p separado. Cada admin guarda as linhas mais recentes em memória para o console do cluster no Dashboard, sem plugin; o plugin de Logs, quando ativo, também guarda o histórico por implantação para a tela de Logs de implantação.",
  "en:network.logsPropagates":
    "No restart needed. Any admin can change it: a secondary admin's change goes to the main node, and the other nodes confirm the policy with it before adopting.",
  "pt-BR:network.logsPropagates":
    "Não precisa reiniciar. Qualquer admin pode mudar: a mudança de um admin secundário vai para o principal, e os demais nós confirmam a política com ele antes de adotar.",
  "en:keys.nodeHint":
    "The token works on this node only and never leaves it. It keeps working when this node joins another network, so clients need no change.",
  "pt-BR:keys.nodeHint":
    "O token funciona só neste nó e nunca sai dele. Ele continua valendo quando este nó entra em outra rede, então os clientes não precisam mudar nada.",
  "en:keys.issuedDetail":
    "This is the only time this token is shown. This node keeps only its hash and the start and end you see in the list, so copy it now and store it somewhere safe.",
  "pt-BR:keys.issuedDetail":
    "Esta é a única vez que este token aparece. Este nó guarda só o hash dele e o começo e o fim que você vê na lista, então copie agora e guarde num lugar seguro.",
  "en:chat.noModel": "One piece is missing: the network is not serving any model",
  "pt-BR:chat.noModel": "Falta uma peça: a rede não está servindo nenhum modelo",
  "en:chat.noModelDetail": "The machines are here, but there is no mind to put together yet. Deploy a model and every piece starts talking.",
  "pt-BR:chat.noModelDetail": "As máquinas estão aqui, mas ainda não há uma mente para montar. Implante um modelo e todas as peças começam a conversar.",
  "en:publicNetworks.noMatchesDetail": "Try another search or filter.",
  "pt-BR:publicNetworks.noMatchesDetail": "Tente outra busca ou outro filtro.",
  "en:plugins.state.active": "License active",
  "pt-BR:plugins.state.active": "Licença ativa",
  "en:deploy.knob.hidden_state_dtypeHint":
    "Controls bytes sent between inference peers. f16 remains the default; f32 preserves the in-memory activation values but doubles payload size. f8 and groupwise int4 are opt-in lossy formats and require every selected peer to advertise support.",
  "pt-BR:deploy.knob.hidden_state_dtypeHint":
    "Controla os bytes enviados entre peers de inferência. f16 continua como padrão; f32 preserva os valores das ativações em memória, mas dobra o tamanho do payload. f8 e int4 por grupo são formatos com perda opcionais e exigem suporte anunciado por todos os peers selecionados.",
  "en:paths.validation":
    "Saving a folder that does not exist yet creates it (only from an absolute path). A path that points to a file is refused.",
  "pt-BR:paths.validation":
    "Salvar uma pasta que ainda não existe cria a pasta (só a partir de um caminho absoluto). Um caminho que aponta para um arquivo é recusado.",
  "pt-BR:deploymentLogs.consoleTitle": "Console do cluster",
  "pt-BR:deploymentLogs.subtitle":
    "O console do processo do cluster. As linhas aparecem na ordem em que chegaram a esta réplica local.",
  // The p2p transport moved from libp2p to iroh: the copy names neither.
  "en:network.addrHint":
    "Leave empty to auto-detect (the public address the relays observed, else this machine's local network address).",
  "pt-BR:network.addrHint":
    "Deixe vazio para detectar automaticamente (um endereço público observado pelos relés, senão o endereço de rede local desta máquina).",
  "en:network.addrPrecedence":
    "Pinned address wins if set; otherwise a public address observed by the relays; otherwise this machine's local network address.",
  "pt-BR:network.addrPrecedence":
    "O endereço fixado vence quando definido; senão, um endereço público observado pelos relés; senão, o endereço de rede local desta máquina.",
  "en:network.firewallUacDetail":
    "Approve the Windows prompt once to allow discovery, QUIC, p2p endpoint and relay traffic.",
  "pt-BR:network.firewallUacDetail":
    "Aprove o pedido do Windows uma vez para liberar descoberta, QUIC, endpoint p2p e relé.",
  "en:network.networkChatHowItWorks":
    "Messages and files travel through the p2p network and are validated by the main node.",
  "pt-BR:network.networkChatHowItWorks":
    "Mensagens e arquivos viajam pela rede p2p e são validados pelo nó principal.",
  "en:network.tlsHowItWorks":
    "TLS between nodes matters most when inference crosses the internet. If everything runs locally over 127.0.0.1, communication between nodes mainly uses the p2p endpoints (QUIC), which are encrypted by nature - TLS is optional in that case and may even reduce inference speed.",
  "pt-BR:network.tlsHowItWorks":
    "O TLS entre nós vale sobretudo quando a inferência atravessa a internet. Se tudo corre localmente por 127.0.0.1, a comunicação entre nós passa principalmente por p2p, que já é segura por natureza - o TLS torna-se opcional nesse caso e pode inclusive reduzir a velocidade da inferência.",
  "en:network.traversalCircuits":
    "Relay addresses",
  "pt-BR:network.traversalCircuits":
    "Endereços de relé",
  "en:network.traversalReservations":
    "Relays connected",
  "pt-BR:network.traversalReservations":
    "Relés conectados",
  "en:networkChat.hint":
    "Enter sends. Files are sent through the p2p network.",
  "pt-BR:networkChat.hint":
    "Enter envia. Arquivos são enviados pela rede p2p.",
  "en:preferences.accessSubtitle":
    "Choose where the administration interface listens. Inference pipeline routes remain available over IPv4 and IPv6 as a fallback for the p2p tunnel.",
  "pt-BR:preferences.accessSubtitle":
    "Escolha de onde a interface de administração aceita conexões. As rotas da pipeline de inferência continuam disponíveis por IPv4 e IPv6 como reserva para o túnel p2p.",
  "en:setupWizard.tlsDetail":
    "Optional extra encryption for control links. The p2p endpoints already encrypt peer connections (QUIC).",
  "pt-BR:setupWizard.tlsDetail":
    "Criptografia extra opcional para os links de controle. Os endpoints p2p já criptografam as conexões entre nós (QUIC).",
};

// Keys whose screens left the POM. The detailed execution telemetry now lives
// in the plugin that claims the `chat.telemetry` slot, with its own catalog.
const MOVED_TO_PLUGINS = new Set([
  "chat.generationSpeed",
  "chat.prefillSpeed",
  "chat.promptTokensUnit",
  "chat.rateUnavailable",
  "chat.tokensPerSecondUnit",
  "chat.totalTime",
  "chat.ttft",
  "chat.ttftClient",
  "chat.ttftPipeline",
]);
// Keys of the repetition-cycle detector, removed from the POM with it, of
// the one-machine limit a whole model no longer has, of the profiles
// renamed to `worker` and `visitor`, of sending files between machines, and of
// the inference engine selector.
const KEPT_MODEL_PROVIDER_KEYS = new Set([
  "remoteModels.downloadFailed",
  "remoteModels.downloadStarted",
  "remoteModels.downloadStartedOn",
]);
const removed = (key: string) =>
  /^(profile|network\.enrollment|publicNetworks\.roleTip|quickSetup\.role)\.(node|infer)$/.test(key) ||
  key.startsWith("deploy.cycleDetection") ||
  key.includes(".knob.cycle_detection_") ||
  key.startsWith("deploy.wholeSingleMachine") ||
  // Sending files between machines, retired with deployments that copy.
  /^(sendFile\.|deploy\.copies|deploy\.copy)/.test(key) ||
  // The Shards and pipeline slicing screens, retired with ranges served from the whole model.
  /^(shards\.|nav\.shards$|nav\.sliceModels$)/.test(key) ||
  // The model table no longer has a Slice button or its local-slicing footnote.
  /^models\.(localSlice|slice)$/.test(key) ||
  // Search Models, the downloads and the token moved to the Hugging Face
  // plugin, with their copy; the deploy screen's "Download here" keeps three.
  (/^(remoteModels|huggingFace)\./.test(key) && !KEPT_MODEL_PROVIDER_KEYS.has(key)) ||
  /^nav\.(remoteModels|fullModels|transfers)$/.test(key) ||
  // The inference engine selector, retired with the own MoE engine: llama.cpp runs every model.
  /^inspector\.(engine\.(auto|dense|moe)|inferenceMode|inferenceModeHint)$/.test(key) ||
  key === "deployStudio.moeNeedsMetadata" ||
  // The trust document, its anchoring screen, Sharing, the principal transfer
  // and the trust chain's version panel, retired with the network key identity.
  /^(trustGuide\.|trustAnchor\.|adminAuthority\.(resign|successor|pending|noSecondarySuccessor|noActiveSuccessor)|notifications\.(principalTransfer|viewAdministration))/.test(key) ||
  /^network\.(clusterVersion(Current|Eyebrow|NewerOn|NoChange|Outdated|Subtitle|Sync|SyncFailed|Synced|Title)|sharingSubtitle|sharingTitle|shareSubtitle)$/.test(key) ||
  /^(nav\.(sharing|trustAnchor|trustMachine)|sidebar\.leaveNetworkDescription)$/.test(key) ||
  // The slice folder left the Storage screen with virtual slices.
  /^paths\.(maxShardGb|maxShardGbHint|received|shardDetail|shardFolder|defaultHint|usageAria|usedOf)$/.test(key) ||
  // The API keys screen's subtitle is `keys.tokenSubtitle`; this one was drawn nowhere.
  key === "keys.inferenceSubtitle";
const moved = (key: string) =>
  key.startsWith("chat.telemetry.") || MOVED_TO_PLUGINS.has(key) || removed(key);

describe("ICU locale equivalence", () => {
  it("keeps the CSV key order stable", () => {
    expect(messageKeys("en")).toEqual([...messageKeys("en")].sort());
  });

  it("keeps every key from the reference dump in both locales", () => {
    for (const locale of ["en", "pt-BR"] as const) {
      const expected = new Set(dump.records
        .filter((record) => record.locale === locale && !moved(record.key))
        .map((record) => record.key));
      expect([...expected].filter((key) => !messageKeys(locale).includes(key))).toEqual([]);
    }
  });

  it("renders reference cases identically, with explicit product-copy revisions", () => {
    for (const record of dump.records) {
      if (moved(record.key)) continue;
      const expected = copyUpdates[`${record.locale}:${record.key}`] ?? record.result;
      expect(
        formatMessage(record.locale, record.key, dump.valuesByCase[record.case]),
        `${record.locale} ${record.key} ${record.case}`,
      ).toBe(expected);
    }
  });
});
