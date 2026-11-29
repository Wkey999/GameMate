import { useEffect, useState } from 'react';
import { loadCompanionArtwork, type CompanionArtwork } from '../services/coreBridge';

export function useCompanionArtwork(id: string | undefined) {
  const [loaded, setLoaded] = useState<{ id: string; artwork?: CompanionArtwork }>();

  useEffect(() => {
    if (!id) return;
    let active = true;
    void loadCompanionArtwork(id).then(
      (artwork) => { if (active) setLoaded({ id, artwork }); },
      () => { if (active) setLoaded({ id }); },
    );
    return () => { active = false; };
  }, [id]);

  return loaded?.id === id ? loaded?.artwork : undefined;
}
