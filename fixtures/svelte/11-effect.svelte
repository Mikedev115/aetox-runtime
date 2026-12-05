<script>
  let count = $state(0);
  let seen = $state(0);
  $effect(() => {
    seen = count;
  });
</script>

<button onclick={() => count += 1}>count={count} seen={seen}</button>
