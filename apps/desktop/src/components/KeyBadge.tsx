/** Whether an agent proved that it holds a device key. Anything but a clear yes from the engine counts as no. */
export function KeyBadge({ keyed }: { keyed: boolean | undefined }) {
  return keyed === true ? (
    <span className="badge badge-ready">Device key confirmed</span>
  ) : (
    <span className="badge badge-needs_you">No device key</span>
  );
}
