import { describe, it, expect, beforeEach, vi } from 'vitest';
import { Appearance } from 'react-native';
import { UnistylesRuntime } from 'react-native-unistyles';

const mem = vi.hoisted(() => new Map<string, string | number | boolean>());
vi.mock('react-native-mmkv', () => ({
  createMMKV: () => ({
    getString: (k: string) => mem.get(k) as string | undefined,
    getNumber: (k: string) => mem.get(k) as number | undefined,
    getBoolean: (k: string) => mem.get(k) as boolean | undefined,
    set: (k: string, v: string | number | boolean) => void mem.set(k, v),
    remove: (k: string) => void mem.delete(k),
  }),
}));

import { _reloadAparenciaForTests, papelNaPastaAtual, useAparencia } from './aparencia';

const tick = () => new Promise((r) => setTimeout(r, 0));

describe('aparencia', () => {
  beforeEach(() => { mem.clear(); _reloadAparenciaForTests(); });

  it('botões de resposta: Destacado sem nada gravado ou com valor desconhecido, e o Discreto fica gravado', () => {
    expect(useAparencia.getState().answerButtons).toBe('prominent');
    useAparencia.getState().setAnswerButtons('subtle');
    expect(mem.get('aparencia.answerButtons')).toBe('subtle');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().answerButtons).toBe('subtle');
    mem.set('aparencia.answerButtons', 'neon');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().answerButtons).toBe('prominent');
  });

  it('as ferramentas começam à mostra e a escolha de esconder fica gravada', () => {
    expect(useAparencia.getState().hideTools).toBe(false);
    useAparencia.getState().setHideTools(true);
    _reloadAparenciaForTests();
    expect(useAparencia.getState().hideTools).toBe(true);
  });

  it('restaura a opção Terminal gravada nas chamadas de ferramenta', () => {
    useAparencia.getState().setFerramentas('terminal');
    expect(mem.get('aparencia.ferramentas')).toBe('terminal');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().ferramentas).toBe('terminal');
    useAparencia.getState().setFerramentas('classic');
    expect(mem.get('aparencia.ferramentas')).toBe('classic');
  });

  it('restaura o estilo Claude Desktop gravado nas chamadas de ferramenta', () => {
    useAparencia.getState().setFerramentas('claudeDesktop');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().ferramentas).toBe('claudeDesktop');
  });

  it('o Clássico recolorido antes da paleta nova guarda as cores anteriores até a pessoa escolher outra paleta', async () => {
    const decide = (saved: Record<string, string | number>) => {
      mem.clear();
      for (const [k, v] of Object.entries(saved)) mem.set(k, v);
      _reloadAparenciaForTests();
      return useAparencia.getState().classicBefore;
    };
    expect(decide({})).toBe(false);
    useAparencia.getState().setAcento('#2f9e5b');
    await tick();
    _reloadAparenciaForTests();
    expect(useAparencia.getState().classicBefore).toBe(false);
    expect(decide({ 'aparencia.acento': '#2f9e5b', 'aparencia.paleta': 'neutral' })).toBe(false);
    expect(decide({ 'aparencia.tinta': 1 })).toBe(true);
    expect(decide({ 'aparencia.acento': '#2f9e5b' })).toBe(true);
    useAparencia.getState().setPaleta('classic');
    await tick();
    _reloadAparenciaForTests();
    expect(useAparencia.getState()).toMatchObject({ classicBefore: false, acento: '#2f9e5b' });
  });

  it('tema padrão é system', () => {
    expect(useAparencia.getState().tema).toBe('system');
  });

  it('setTema persiste e valor desconhecido cai em system', () => {
    useAparencia.getState().setTema('dark');
    expect(mem.get('aparencia.tema')).toBe('dark');
    mem.set('aparencia.tema', 'roxo');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().tema).toBe('system');
  });

  it('tema fixo vale também para o nativo (vidro, teclado); system devolve ao iPhone', () => {
    const espia = vi.spyOn(Appearance, 'setColorScheme');
    useAparencia.getState().setTema('light');
    expect(espia).toHaveBeenLastCalledWith('light');
    useAparencia.getState().setTema('system');
    expect(espia).toHaveBeenLastCalledWith('unspecified');
    espia.mockRestore();
  });

  it('idioma padrão system, persiste e valor desconhecido cai em system', () => {
    expect(useAparencia.getState().idioma).toBe('system');
    useAparencia.getState().setIdioma('en');
    expect(mem.get('aparencia.idioma')).toBe('en');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().idioma).toBe('en');
    mem.set('aparencia.idioma', 'roxo');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().idioma).toBe('system');
  });

  it('pensamentoTools padrão busca e persiste', () => {
    expect(useAparencia.getState().pensamentoTools).toBe('busca');
    useAparencia.getState().setPensamentoTools('tudo');
    expect(mem.get('aparencia.pensamentoTools')).toBe('tudo');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().pensamentoTools).toBe('tudo');
    mem.set('aparencia.pensamentoTools', 'roxo');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().pensamentoTools).toBe('busca');
  });

  it('agrupar padrão server, persiste e valor desconhecido cai em server', () => {
    expect(useAparencia.getState().agrupar).toBe('server');
    useAparencia.getState().setAgrupar('project');
    expect(mem.get('lista.agrupar')).toBe('project');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().agrupar).toBe('project');
    mem.set('lista.agrupar', 'roxo');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().agrupar).toBe('server');
  });

  it('homeScreen abre em sessões, persiste a escolha e rejeita valor desconhecido', () => {
    expect(useAparencia.getState().homeScreen).toBe('sessions');
    useAparencia.getState().setHomeScreen('newConversation');
    expect(mem.get('aparencia.homeScreen')).toBe('newConversation');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().homeScreen).toBe('newConversation');
    useAparencia.getState().setHomeScreen('sessions');
    expect(mem.get('aparencia.homeScreen')).toBe('sessions');
    mem.set('aparencia.homeScreen', 'unknown');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().homeScreen).toBe('sessions');
  });

  it('material: padrões, persistência e valor gravado inválido', async () => {
    const s = useAparencia.getState();
    expect(s.fundo).toBe('flat');
    expect(s.imagemUri).toBeNull();
    expect(s.panelAlpha).toBe(0.86);
    expect(s.surfaceAlpha).toBe(1);
    expect(s.acento).toBeNull();

    s.setFundo('aurora');
    s.setPanelAlpha(0.5);
    s.setSurfaceAlpha(0.4);
    s.setAcento('#ff0000');
    // O estado muda na hora; a gravação espera o apply do tema (um tick, uma vez pros três).
    expect(useAparencia.getState().panelAlpha).toBe(0.5);
    expect(mem.has('aparencia.panelAlpha')).toBe(false);
    await tick();
    expect(mem.get('aparencia.fundo')).toBe('aurora');
    expect(mem.get('aparencia.panelAlpha')).toBe(0.5);
    expect(mem.get('aparencia.surfaceAlpha')).toBe(0.4);
    expect(mem.get('aparencia.acento')).toBe('#ff0000');

    _reloadAparenciaForTests();
    expect(useAparencia.getState().fundo).toBe('aurora');
    expect(useAparencia.getState().panelAlpha).toBe(0.5);
    expect(useAparencia.getState().acento).toBe('#ff0000');

    mem.set('aparencia.fundo', 'roxo');
    mem.set('aparencia.acento', 'azul');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().fundo).toBe('flat');
    expect(useAparencia.getState().acento).toBeNull();
  });

  it('panelAlpha nunca desce do piso, surfaceAlpha não passa de 1 e NaN cai no padrão', () => {
    useAparencia.getState().setPanelAlpha(0);
    expect(useAparencia.getState().panelAlpha).toBe(0.3);
    useAparencia.getState().setSurfaceAlpha(2);
    expect(useAparencia.getState().surfaceAlpha).toBe(1);
    // Math.min(1, NaN) é NaN: sem o guarda o tema receberia rgba(...,NaN) e nenhuma cor pintaria.
    useAparencia.getState().setPanelAlpha(Number.NaN);
    expect(useAparencia.getState().panelAlpha).toBe(0.86);
    useAparencia.getState().setSurfaceAlpha(Number.NaN);
    expect(useAparencia.getState().surfaceAlpha).toBe(1);
  });

  it('vários setters no mesmo tick aplicam o material uma vez só', async () => {
    const espia = vi.spyOn(UnistylesRuntime, 'updateTheme');
    const s = useAparencia.getState();
    s.setPanelAlpha(0.7);
    s.setPanelAlpha(0.6);
    s.setSurfaceAlpha(0.5);
    await tick();
    // dois temas × UM apply: sem a coalescência seriam seis chamadas
    expect(espia).toHaveBeenCalledTimes(2);
    expect(mem.get('aparencia.panelAlpha')).toBe(0.6);
    espia.mockRestore();
  });

  it('papel salvo com a pasta antiga do app aponta pra pasta atual', () => {
    const antiga = 'file:///var/mobile/Containers/Data/Application/E6E3E4A9/Documents/wallpaper-1791020252088.jpg';
    const pasta = 'file:///var/mobile/Containers/Data/Application/0F1A2B3C/Documents/';
    expect(papelNaPastaAtual(antiga, pasta)).toBe(`${pasta}wallpaper-1791020252088.jpg`);
    expect(papelNaPastaAtual(antiga, null)).toBe(antiga);
    expect(papelNaPastaAtual('content://media/foto.jpg', pasta)).toBe('content://media/foto.jpg');
    expect(papelNaPastaAtual(null, pasta)).toBeNull();
  });

  it('setImagemUri(null) apaga a foto e volta pro fundo flat', async () => {
    mem.set('aparencia.fundo', 'image');
    mem.set('aparencia.imagemUri', 'file:///x.jpg');
    _reloadAparenciaForTests();
    await useAparencia.getState().setImagemUri(null);
    expect(useAparencia.getState().imagemUri).toBeNull();
    expect(useAparencia.getState().fundo).toBe('flat');
    // A gravação entra no mesmo lote do material, no tick seguinte.
    await tick();
    expect(mem.has('aparencia.imagemUri')).toBe(false);
    expect(mem.get('aparencia.fundo')).toBe('flat');
  });

  it('ordem das máquinas: vazia sem nada gravado, fica gravada no aparelho e ignora o que não é lista de ids', () => {
    expect(useAparencia.getState().machineOrder).toEqual([]);
    useAparencia.getState().setMachineOrder(['dp', 'nb']);
    expect(mem.get('lista.machineOrder')).toBe('["dp","nb"]');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().machineOrder).toEqual(['dp', 'nb']);
    mem.set('lista.machineOrder', '{"x":1}');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().machineOrder).toEqual([]);
    mem.set('lista.machineOrder', '["vm",3,"nb"]');
    _reloadAparenciaForTests();
    expect(useAparencia.getState().machineOrder).toEqual(['vm', 'nb']);
  });
});
