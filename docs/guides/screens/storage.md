---
id: screen-storage
label: Storage
summary: Where models, slices and plugin projects live on this machine
title: Storage
route: /config/storage
order: 310
---

:::lead
Storage tells this machine where to look for models, plus the shared folder plugins use for projects.
:::

![Storage: the project workspace, the folders of full models and, on the right, what automatic detection would find.](../images/en/storage.webp)

:::cards
### Project workspace
One shared root for user projects and the data of every plugin, separate from the model folders. Blank restores the default.
### Full models
Read-only folders, each read for what it is: an Ollama store, an LM Studio library or a plain GGUF folder. **Add another folder** for more. A file copied into one of them by hand shows up after **Rescan folders**, without waiting for the next scan.
A file another machine sends lands in one of the full model folders: the first one, or the one you pick when accepting the offer. There is no slice folder any more: a deploy serves each range straight from the whole model (virtual slices).
:::

:::note Saving
As soon as something changes, **Save** appears at the bottom of the screen, with **Discard changes** beside it. Going to another screen before saving asks first: **Stay** keeps you there to save, **Leave without saving** drops the changes.
:::

:::note A folder that does not exist yet
Saving a folder that does not exist creates it, as long as the path is absolute. A path that points to a file is refused.
:::

:::deep docs/subsystems/slicing.md
Catalog reads and where slices are written
:::
