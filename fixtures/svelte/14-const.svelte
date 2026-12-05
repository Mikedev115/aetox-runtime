<script>
  let items = [1, 2, 3];
</script>

{#each items as n}
  {@const sq = n * n}
  <p>{n} squared is {sq}</p>
{/each}
