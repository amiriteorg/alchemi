export const Avatar = ({ name }: { name: string }) => (
  <section>
    <img src="/avatar.png" />
    <img alt={name} src="/avatar.png" />
    <img alt="" src="/decoration.png" />
  </section>
);
