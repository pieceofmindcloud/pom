---
id: screen-models
label: Models
summary: The whole GGUF files found on this machine
title: Models
route: /models
order: 60
---

:::lead
Models lists every whole GGUF model this machine found in its model folders: an Ollama store, an LM Studio library or a plain folder of GGUF files. Multipart models stay as one model entry, with each physical part (for example, `0001-of-0004`) and its size listed underneath; each part can be deleted individually. The **Image**, **Vision (mmproj)** and **MTP drafts** tabs list their local files and let you delete them individually. Every deletion asks for confirmation in a dialog; deleting a file currently used by the running model or as its active projector/draft shows an additional interruption warning. To download a model, use Search Models, the Hugging Face plugin's screen.
:::

![Models: one row per model, with its source, layers, architecture, vision projector, size and actions.](../images/en/models.webp)

:::video https://www.youtube.com/watch?v=lCYW3TJ70M8
Video: the Models screens - full models, slices and transfers - explained.
:::

:::cards
### Layers and architecture
Read from the GGUF header, without loading the model. The number of layers is what a deploy divides into ranges.
### Vision and MTP files
The **Vision (mmproj)** and **MTP drafts** tabs show the local files, paths, metadata and sizes. The vision projector associated with a model is also shown on its row. **Vision and MTP** links a projector or an MTP draft found anywhere in the network to this model.
### Image models
The **Image** tab lists image files in the same folders with what each one is: diffusion model, text encoder, VAE, checkpoint, LoRA, ControlNet, CLIP Vision or upscaler, read from the file's own header, never from its name. Family and data type come from the same header. These files are deleted here; they are not sliced.
### Audio models
The **Audio** tab lists the speech to text models (Whisper's `ggml-*.bin` files), recognized by their header: the Whisper size (tiny, base, small, medium, large) and whether the model is multilingual or English only. An administrator sees the files of every machine of the network, each with the machines that hold it; anyone else sees this machine's. They are served by the Whisper plugin from the Deploy screen's **Audio model** mode.
:::

:::note Where these files come from
The folders scanned are set in Settings > Storage. **Scan again** reads them once more after you copy a file by hand.
:::

:::note Nothing is copied to deploy
A deploy serves each machine's range straight from its own copy of the whole GGUF: no slice is written and no weights travel over the network. While an older admin's transfer is running, a **Transfers** tab shows here too.
:::

:::deep docs/subsystems/slicing.md
How a GGUF is read and cut
:::
