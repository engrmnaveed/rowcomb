# Measuring checkpoints

Throwaway code from step 2, kept so that [the numbers](../../docs/measurements.md) can be repeated. It is not a part of Rowcomb, and nothing may use it.

It empties and refills the database it is given. Only use it with a container that you started for it:

```bash
docker run -d --name rowcomb-test-measure --memory 4g --cpus 2 -e POSTGRES_HOST_AUTH_METHOD=trust -e POSTGRES_DB=orchard_dev -p 127.0.0.1:55432:5432 postgres:17-alpine
./seed.sh rowcomb-test-measure
cargo run --release -- "host=127.0.0.1 port=55432 user=postgres dbname=orchard_dev" 3
docker rm -f rowcomb-test-measure
```
