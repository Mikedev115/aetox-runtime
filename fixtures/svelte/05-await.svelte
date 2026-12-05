<script>
  let p = Promise.resolve(7);
</script>

{#await p}
  <p>waiting</p>
{:then v}
  <p>got {v}</p>
{:catch e}
  <p>{e.message}</p>
{/await}
