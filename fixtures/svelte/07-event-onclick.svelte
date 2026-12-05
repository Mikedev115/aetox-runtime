<script>
  let hits = 0;
  function bump() {
    hits += 1;
  }
</script>

<button onclick={bump}>{hits}</button>
