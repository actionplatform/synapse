const SITE = "https://synapseclouddev.github.io/synapse";

const link = "underline underline-offset-2 hover:text-foreground";

export function Legal() {
  return (
    <p className="text-center text-xs text-muted-foreground">
      <a href={`${SITE}/privacy/`} target="_blank" rel="noopener noreferrer" className={link}>
        Privacy Policy
      </a>
      {" · "}
      <a href={`${SITE}/terms/`} target="_blank" rel="noopener noreferrer" className={link}>
        Terms of Use
      </a>
    </p>
  );
}
