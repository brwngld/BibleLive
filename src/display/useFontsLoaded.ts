import { useEffect, useState } from "react";

/** Goes up each time a font finishes loading. Text measured before then was
 *  measured in another font, so its size must be worked out again. */
export function useFontsLoaded(): number {
  const [loaded, setLoaded] = useState(0);
  useEffect(() => {
    const again = () => setLoaded((n) => n + 1);
    document.fonts.addEventListener("loadingdone", again);
    return () => document.fonts.removeEventListener("loadingdone", again);
  }, []);
  return loaded;
}
