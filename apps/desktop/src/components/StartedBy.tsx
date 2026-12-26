/** Marks a goal of another device. Nothing for one of the person at this computer. The name is the one in the list of devices here. */
export function StartedBy({ name }: { name: string | null }) {
  if (name === null) return null;
  return (
    <span className="badge badge-agent started-by" title={name}>
      Started by <bdi>{name}</bdi>
    </span>
  );
}
