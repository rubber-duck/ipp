import {
  createElement,
  Fragment,
  useContext,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { AttachmentContext } from "../composition/attached-world.js";
import type { ReactWorldContainer } from "../reconciler/host-config.js";
import type { GuiSkinDefinition } from "./skin-types.js";

type Assets = NonNullable<GuiSkinDefinition["assets"]>;
interface Selection {
  readonly skin: GuiSkinDefinition;
  readonly scope: string;
  readonly resource?: ReactNode;
}

interface SkinSelection {
  readonly id: string;
  readonly container: ReactWorldContainer | null;
  readonly serial: number;
  readonly selected: Selection | undefined;
  readonly resources: ReadonlyMap<Assets, Selection>;
}

/** Prepare a new immutable resource bundle while the previous skin stays visible. */
export function useSkinSelection(
  id: string,
  skin: GuiSkinDefinition | undefined,
  retainSkins?: readonly GuiSkinDefinition[],
) {
  const container = useContext(AttachmentContext);
  const committed = useRef<SkinSelection | undefined>(undefined);
  const previous =
    committed.current?.id === id && committed.current.container === container
      ? committed.current
      : undefined;
  let serial = committed.current?.serial ?? 0;
  let requested: Selection | undefined;
  if (skin?.assets) {
    if (!skin.assetIds?.length)
      throw new Error("A skin with assets must declare its required assetIds");
    const known = previous?.resources.get(skin.assets);
    if (known) requested = { ...known, skin };
    else {
      const index = serial++;
      const scope = index === 0 ? id : `${id}/resources/${index}`;
      requested = {
        skin,
        scope,
        resource: createElement(Fragment, { key: scope }, skin.assets(scope)),
      };
    }
  } else if (skin) requested = { skin, scope: id };

  const loaded = (entry: Selection) =>
    entry.skin.assetIds!.every(
      (name) =>
        container?.commits.assets.get(`${entry.scope}/${name}`)?.status ===
        "loaded",
    );
  const ready = useSyncExternalStore(
    (changed) => container?.commits.assets.subscribe(changed) ?? (() => {}),
    () => !requested?.skin.assets || loaded(requested),
  );
  const selected = ready ? requested : previous?.selected;
  const resources = new Map<Assets, Selection>();
  // Only keep bundles already prepared in this provider. The caller bounds
  // their lifetime by removing skins from the list or removing the provider.
  if (previous && retainSkins?.length)
    for (const [assets, entry] of previous.resources)
      if (retainSkins.some((skin) => skin.assets === assets) && loaded(entry))
        resources.set(assets, entry);

  for (const entry of [selected, requested])
    if (entry?.skin.assets) resources.set(entry.skin.assets, entry);
  useLayoutEffect(() => {
    committed.current = { id, container, serial, selected, resources };
  });
  return {
    selected,
    resources: [...resources.values()].map((entry) => entry.resource),
  };
}
