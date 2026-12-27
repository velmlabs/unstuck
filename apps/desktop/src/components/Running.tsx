import { useEffect, useState } from 'react';

export const timeOf = (at: number) => new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

/** For work that does not say how far it is: that it still goes on, once that takes longer than a minute. */
export function Running({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [since]);
  const minutes = Math.floor((now - since) / 60_000);
  return minutes > 0 ? (
    <span className="muted tabular">
      Still running after {minutes} {minutes === 1 ? 'minute' : 'minutes'}.
    </span>
  ) : null;
}
