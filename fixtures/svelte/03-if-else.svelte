<script>
  let n = 2;
</script>

{#if n > 2}
  <p>big</p>
{:else if n === 2}
  <p>two</p>
{:else}
  <p>small</p>
{/if}
