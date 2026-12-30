import { Redirect } from 'expo-router';

/** O endereço de antes: o envio agora mora na tela de cada máquina. */
export default function SharedConfig() {
  return <Redirect href={'/config/maquinas' as never} />;
}
