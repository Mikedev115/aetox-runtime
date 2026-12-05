<script>
  let items = ['a', 'b', 'c'];
</script>

<ul>
  {#each items as item, i}
    <li>{i}:{item}</li>
  {/each}
</ul>
