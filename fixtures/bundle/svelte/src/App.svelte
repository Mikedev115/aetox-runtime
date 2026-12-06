<script lang="ts">
  import Child from './Child.svelte'
  let name: string = 'aetox'
  const count: number = 2
</script>

<h1>hello {name} {count}</h1>
<Child label="from parent" />

<style>
  h1 {
    color: rgb(20, 40, 80);
  }
</style>
