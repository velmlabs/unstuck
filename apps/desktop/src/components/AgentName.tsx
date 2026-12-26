/** An agent without a device key can pick the name of a device, so its name is not shown as a fact. */
export function AgentName({ agent }: { agent: { keyName: string; keyed?: boolean } }) {
  return agent.keyed === true ? (
    agent.keyName
  ) : (
    <>
      An agent that calls itself “<bdi>{agent.keyName}</bdi>”
    </>
  );
}
