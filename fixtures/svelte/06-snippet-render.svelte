{#snippet row(label, value)}
  <dt>{label}</dt>
  <dd>{value}</dd>
{/snippet}

<dl>
  {@render row('a', 1)}
  {@render row('b', 2)}
</dl>
