<script>
  let w = $state(0);
</script>

<svelte:window onresize={() => w = window.innerWidth} />
<p>{w}</p>
